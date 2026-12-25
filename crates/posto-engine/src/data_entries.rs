//! Adding and removing entries of a data document (an Astro file-loader
//! collection, where one JSON, YAML or TOML file holds many entries).
//! Ported from `dataEntries.ts`.

use crate::date_values::js_trim;
use crate::form_model::writable;
use posto_core::js::scalar_string;
use posto_core::project::data_document::{
    append_data_entry, parse_data_document, remove_data_entry, serialize_data_document,
    DataEntryLocator, DocumentFormat,
};
use posto_core::schema::filename::new_entry_values;
use posto_core::{Collection, DataFormat, FileEntry, FileGroup};
use serde_json::{Map, Value};

/// The data-document parser's name for a collection's format.
pub fn document_format(format: DataFormat) -> DocumentFormat {
    match format {
        DataFormat::Json => DocumentFormat::Json,
        DataFormat::Yaml => DocumentFormat::Yaml,
        DataFormat::Toml => DocumentFormat::Toml,
    }
}

/// `untitled`, then `untitled-2`, `untitled-3`, ... until no entry has it.
fn next_id(group: &FileGroup) -> String {
    let taken = |name: &str| group.files.iter().any(|file| file.name == name);
    if !taken("untitled") {
        return "untitled".to_string();
    }
    (2..)
        .map(|index| format!("untitled-{index}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_default()
}

/// The id a draft asks for: its `id`, else its `slug`, when a string or
/// number.
fn requested_id(draft: Option<&Map<String, Value>>) -> String {
    let Some(draft) = draft else {
        return String::new();
    };
    let id = match draft.get("id") {
        None | Some(Value::Null) => draft.get("slug"),
        some => some,
    };
    match id {
        Some(value @ (Value::String(_) | Value::Number(_))) => {
            js_trim(&scalar_string(value)).to_string()
        }
        _ => String::new(),
    }
}

/// A new entry added to a data document's `source`: its id and the
/// document's new text. Without a draft the entry starts like any new one: see
/// [`new_entry_values`].
pub fn add_data_entry(
    source: &str,
    group: &FileGroup,
    collection: &Collection,
    draft: Option<&Map<String, Value>>,
) -> Result<(String, String), String> {
    let data_file = collection
        .data_file
        .as_ref()
        .ok_or("Collection is not backed by a data document")?;
    let mut parsed = parse_data_document(source, document_format(data_file.format));
    if let Some(error) = parsed.error.clone() {
        return Err(error);
    }
    let requested = requested_id(draft);
    if !requested.is_empty() && group.files.iter().any(|file| file.name == requested) {
        return Err(format!("An entry named {requested} already exists"));
    }
    let id = if requested.is_empty() {
        next_id(group)
    } else {
        requested.clone()
    };
    let mut value = Map::from_iter([("id".to_string(), Value::String(id.clone()))]);
    let starting = || new_entry_values("", collection);
    let mut given = draft.cloned().unwrap_or_else(starting);
    if requested.is_empty() {
        given.shift_remove("id");
    }
    value.extend(given);
    let format = parsed.doc.format();
    for field in &collection.fields {
        if value.get(&field.name).is_some_and(Value::is_null) {
            match writable(field, &Value::Null, format) {
                Some(empty) => value.insert(field.name.clone(), empty),
                None => value.shift_remove(&field.name),
            };
        }
    }
    let Some(entry) = append_data_entry(&mut parsed, &value) else {
        return Err("Unsupported data document shape".to_string());
    };
    // Written like form edits, so dates are dates where the format has them.
    for field in &collection.fields {
        if let Some(value) = value.get(&field.name) {
            let path = [entry.path.as_slice(), &[field.name.as_str().into()]].concat();
            parsed.doc.set_field(&path, field, value);
        }
    }
    Ok((id, serialize_data_document(&parsed)))
}

/// Adds an entry to the collection's data document on disk and returns its
/// id. Blocks.
pub fn create_data_document_entry(
    group: &FileGroup,
    collection: &Collection,
    draft: Option<&Map<String, Value>>,
) -> Result<String, String> {
    use posto_backend::fs;
    if collection.data_file.is_none() {
        return Err("Collection is not backed by a data document".to_string());
    }
    let source = fs::read_text_file(group.path.clone())?;
    let (id, content) = add_data_entry(&source, group, collection, draft)?;
    fs::write_text_file(group.path.clone(), content)?;
    Ok(id)
}

/// The data document without `file`'s entry.
pub fn remove_data_entry_from(source: &str, file: &FileEntry) -> Result<String, String> {
    let entry = file
        .data_entry
        .as_ref()
        .ok_or("File is not a data-document entry")?;
    if entry.path.is_empty() {
        return Err(format!(
            "{} is a single file, so it has no entry to delete.",
            entry.id
        ));
    }
    let mut parsed = parse_data_document(source, document_format(entry.format));
    if let Some(error) = parsed.error.clone() {
        return Err(error);
    }
    let locator = DataEntryLocator {
        id: entry.id.clone(),
        path: entry.path.clone(),
    };
    remove_data_entry(&mut parsed, &locator);
    Ok(serialize_data_document(&parsed))
}

/// Removes a data-document entry on disk. Blocks.
pub fn delete_data_document_entry(file: &FileEntry) -> Result<(), String> {
    use posto_backend::fs;
    if file.data_entry.is_none() {
        return Err("File is not a data-document entry".to_string());
    }
    let source = fs::read_text_file(file.path.clone())?;
    let content = remove_data_entry_from(&source, file)?;
    fs::write_text_file(file.path.clone(), content)
}
