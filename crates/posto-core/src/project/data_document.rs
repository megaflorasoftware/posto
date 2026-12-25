//! Data files (JSON, YAML, TOML) holding collection entries, ported from
//! `packages/core/src/project/dataDocument.ts`.
//!
//! YAML edits go through the frontmatter helpers, so comments survive. JSON
//! and TOML edits change plain values, as in the TypeScript; JSON is written
//! like `JSON.stringify(value, null, 2)`, and TOML is merged back into the
//! document as read so its comments survive too (see `toml.rs`).

mod json;
mod toml;

use crate::js::scalar_string;
use crate::pagescms::frontmatter::{
    append_list_item, delete_value, get_value, move_list_item, remove_list_item, set_value,
    SetOptions,
};
use crate::types::{Collection, EntryType, PathSegment};
use crate::yaml::YamlDoc;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DataDocumentFormat {
    Json,
    Yaml,
    Toml,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DataEntryLocator {
    pub id: String,
    /// Path from the document root to the entry object.
    pub path: Vec<PathSegment>,
}

#[derive(Clone, Debug)]
pub struct ParsedDataDocument {
    pub format: DataDocumentFormat,
    /// The plain value of a JSON or TOML document (edits change it). For
    /// YAML it is the value as parsed; read the current one with
    /// [`ParsedDataDocument::current_value`]. `None` when parsing failed.
    pub value: Option<Value>,
    pub yaml: Option<YamlDoc>,
    pub error: Option<String>,
    toml: Option<toml_edit::DocumentMut>,
}

impl ParsedDataDocument {
    /// The document's value as it stands (`yaml.toJS()` for YAML).
    pub fn current_value(&self) -> Option<Value> {
        match &self.yaml {
            Some(doc) if doc.error().is_none() => Some(doc.to_value()),
            Some(_) => None,
            None => self.value.clone(),
        }
    }
}

fn is_record(value: &Value) -> bool {
    value.is_object()
}

/// Entry id/slug, coerced from a primitive. Objects/arrays aren't valid ids.
fn entry_id(item: &Map<String, Value>) -> Option<String> {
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

pub fn data_document_format(path: &str) -> Option<DataDocumentFormat> {
    let ext = path.rsplit('.').next()?.to_lowercase();
    match ext.as_str() {
        "json" => Some(DataDocumentFormat::Json),
        "yaml" | "yml" => Some(DataDocumentFormat::Yaml),
        "toml" => Some(DataDocumentFormat::Toml),
        _ => None,
    }
}

pub fn parse_data_document(source: &str, format: DataDocumentFormat) -> ParsedDataDocument {
    let mut parsed = ParsedDataDocument {
        format,
        value: None,
        yaml: None,
        error: None,
        toml: None,
    };
    match format {
        DataDocumentFormat::Yaml => {
            let doc = YamlDoc::parse(source);
            parsed.error = doc.error().map(str::to_string);
            if parsed.error.is_none() {
                parsed.value = Some(doc.to_value());
            }
            parsed.yaml = Some(doc);
        }
        DataDocumentFormat::Json => match json::parse(source) {
            Ok(value) => parsed.value = Some(value),
            Err(error) => parsed.error = Some(error),
        },
        DataDocumentFormat::Toml => match toml::parse(source) {
            Ok((doc, value)) => {
                parsed.value = Some(value);
                parsed.toml = Some(doc);
            }
            Err(error) => parsed.error = Some(error),
        },
    }
    parsed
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

/// A collection's entries in its document, or all of the document when the
/// collection is that one file, such as a site's settings.
pub fn collection_entries(
    collection: &Collection,
    parsed: &ParsedDataDocument,
) -> Vec<DataEntryLocator> {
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

fn plain_at(value: &Value, path: &[PathSegment]) -> Option<Value> {
    let mut current = value;
    for segment in path {
        current = match (current, segment) {
            (Value::Object(map), PathSegment::Key(key)) => map.get(key)?,
            (Value::Array(items), PathSegment::Index(index)) => items.get(*index)?,
            // `array["key"]` and `object[0]` are undefined for plain JSON.
            (Value::Object(map), PathSegment::Index(index)) => map.get(&index.to_string())?,
            _ => return None,
        };
    }
    Some(current.clone())
}

fn value_at(parsed: &ParsedDataDocument, path: &[PathSegment]) -> Option<Value> {
    match &parsed.yaml {
        Some(doc) => get_value(doc, path),
        None => plain_at(parsed.value.as_ref()?, path),
    }
}

pub fn data_entry_values(
    parsed: &ParsedDataDocument,
    locator: &DataEntryLocator,
) -> Option<Map<String, Value>> {
    match value_at(parsed, &locator.path)? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// The container that holds `path`'s last step, without creating anything.
fn parent_at<'v>(root: &'v mut Value, path: &[PathSegment]) -> Option<&'v mut Value> {
    let (_, parents) = path.split_last()?;
    let mut current = root;
    for segment in parents {
        current = child_mut(current, segment)?;
    }
    (current.is_object() || current.is_array()).then_some(current)
}

fn child_mut<'v>(value: &'v mut Value, segment: &PathSegment) -> Option<&'v mut Value> {
    match (value, segment) {
        (Value::Object(map), PathSegment::Key(key)) => map.get_mut(key),
        (Value::Object(map), PathSegment::Index(index)) => map.get_mut(&index.to_string()),
        (Value::Array(items), PathSegment::Index(index)) => items.get_mut(*index),
        _ => None,
    }
}

/// `ensureParent`: walks to `path`'s parent, replacing anything that isn't an
/// object along the way with `[]` (before an index) or `{}`.
fn ensure_parent<'v>(root: &'v mut Value, path: &[PathSegment]) -> Option<&'v mut Value> {
    if path.is_empty() || !(root.is_object() || root.is_array()) {
        return None;
    }
    let mut current = root;
    for (index, segment) in path[..path.len() - 1].iter().enumerate() {
        let next_is_index = matches!(path[index + 1], PathSegment::Index(_));
        let fresh = || {
            if next_is_index {
                Value::Array(Vec::new())
            } else {
                Value::Object(Map::new())
            }
        };
        let needs_fresh = match child_mut(current, segment) {
            Some(child) => !(child.is_object() || child.is_array()),
            None => true,
        };
        if needs_fresh {
            assign(current, segment, fresh())?;
        }
        current = child_mut(current, segment)?;
    }
    Some(current)
}

/// `parent[key] = value`. An index past the end of an array leaves holes,
/// which JSON writes as null.
fn assign(parent: &mut Value, segment: &PathSegment, value: Value) -> Option<()> {
    match (parent, segment) {
        (Value::Object(map), PathSegment::Key(key)) => {
            map.insert(key.clone(), value);
        }
        (Value::Object(map), PathSegment::Index(index)) => {
            map.insert(index.to_string(), value);
        }
        (Value::Array(items), PathSegment::Index(index)) => {
            if *index >= items.len() {
                items.resize(*index + 1, Value::Null);
            }
            items[*index] = value;
        }
        // A named property on an array never reaches JSON.
        (Value::Array(_), PathSegment::Key(_)) => return None,
        _ => return None,
    }
    Some(())
}

pub fn set_data_value(
    parsed: &mut ParsedDataDocument,
    path: &[PathSegment],
    value: &Value,
    options: SetOptions,
) {
    if let Some(doc) = &mut parsed.yaml {
        set_value(doc, path, value, options);
        return;
    }
    let Some(root) = parsed.value.as_mut() else {
        return;
    };
    let Some(last) = path.last() else {
        return;
    };
    if let Some(parent) = ensure_parent(root, path) {
        assign(parent, last, crate::yaml::js_value(value));
    }
}

pub fn delete_data_value(parsed: &mut ParsedDataDocument, path: &[PathSegment]) {
    if let Some(doc) = &mut parsed.yaml {
        delete_value(doc, path);
        return;
    }
    let Some(root) = parsed.value.as_mut() else {
        return;
    };
    let Some(parent) = parent_at(root, path) else {
        return;
    };
    match (parent, path.last()) {
        (Value::Object(map), Some(PathSegment::Key(key))) => {
            map.shift_remove(key);
        }
        (Value::Object(map), Some(PathSegment::Index(index))) => {
            map.shift_remove(&index.to_string());
        }
        // `delete array[i]` leaves a hole, which JSON writes as null.
        (Value::Array(items), Some(PathSegment::Index(index))) => {
            if let Some(item) = items.get_mut(*index) {
                *item = Value::Null;
            }
        }
        _ => {}
    }
}

pub fn append_data_list_item(parsed: &mut ParsedDataDocument, path: &[PathSegment], value: &Value) {
    if let Some(doc) = &mut parsed.yaml {
        append_list_item(doc, path, value);
        return;
    }
    let pushed = parsed
        .value
        .as_mut()
        .and_then(|root| value_mut(root, path))
        .and_then(Value::as_array_mut)
        .map(|items| items.push(crate::yaml::js_value(value)))
        .is_some();
    if !pushed {
        set_data_value(
            parsed,
            path,
            &Value::Array(vec![value.clone()]),
            SetOptions::default(),
        );
    }
}

fn value_mut<'v>(root: &'v mut Value, path: &[PathSegment]) -> Option<&'v mut Value> {
    let mut current = root;
    for segment in path {
        current = child_mut(current, segment)?;
    }
    Some(current)
}

pub fn remove_data_list_item(parsed: &mut ParsedDataDocument, path: &[PathSegment], index: usize) {
    if let Some(doc) = &mut parsed.yaml {
        remove_list_item(doc, path, index);
        return;
    }
    if let Some(items) = parsed
        .value
        .as_mut()
        .and_then(|root| value_mut(root, path))
        .and_then(Value::as_array_mut)
    {
        if index < items.len() {
            items.remove(index);
        }
    }
}

pub fn move_data_list_item(
    parsed: &mut ParsedDataDocument,
    path: &[PathSegment],
    from: usize,
    to: usize,
) {
    if let Some(doc) = &mut parsed.yaml {
        move_list_item(doc, path, from, to);
        return;
    }
    if let Some(items) = parsed
        .value
        .as_mut()
        .and_then(|root| value_mut(root, path))
        .and_then(Value::as_array_mut)
    {
        if from < items.len() && to < items.len() {
            let item = items.remove(from);
            items.insert(to, item);
        }
    }
}

pub fn serialize_data_document(parsed: &ParsedDataDocument) -> String {
    if let Some(doc) = &parsed.yaml {
        return doc.to_yaml();
    }
    let value = parsed.value.clone().unwrap_or(Value::Null);
    match (parsed.format, &parsed.toml) {
        (DataDocumentFormat::Toml, Some(doc)) => toml::write(doc, &value),
        _ => format!("{}\n", json::stringify(&value)),
    }
}

pub fn remove_data_entry(parsed: &mut ParsedDataDocument, locator: &DataEntryLocator) {
    let Some((last, parent_path)) = locator.path.split_last() else {
        return;
    };
    if let Some(doc) = &mut parsed.yaml {
        match last {
            PathSegment::Index(index) => remove_list_item(doc, parent_path, *index),
            PathSegment::Key(_) => delete_value(doc, &locator.path),
        }
        return;
    }
    let Some(root) = parsed.value.as_mut() else {
        return;
    };
    match (parent_at(root, &locator.path), last) {
        (Some(Value::Array(items)), PathSegment::Index(index)) if *index < items.len() => {
            items.remove(*index);
        }
        (Some(Value::Object(map)), PathSegment::Key(key)) => {
            map.shift_remove(key);
        }
        _ => {}
    }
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
