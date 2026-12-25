//! Adding and removing entries of a data document (an Astro file-loader
//! collection, where one JSON, YAML or TOML file holds many entries).
//! Ported from `dataEntries.ts`.

use crate::date_values::js_trim;
use crate::form_model::writable;
use posto_backend::save::{save_text_file, SaveOutcome};
use posto_core::js::scalar_string;
use posto_core::project::data_document::{
    append_data_entry, append_positional_entry, is_positional, parse_data_document,
    remove_data_entry, serialize_data_document, DataEntryLocator, DocumentFormat,
};
use posto_core::schema::filename::new_entry_values;
use posto_core::{Collection, DataFormat, FileEntry, FileGroup, PathSegment};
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
    let positional = is_positional(collection);
    let requested = match positional {
        true => String::new(),
        false => requested_id(draft),
    };
    if !requested.is_empty() && group.files.iter().any(|file| file.name == requested) {
        return Err(format!("An entry named {requested} already exists"));
    }
    let id = if requested.is_empty() {
        next_id(group)
    } else {
        requested.clone()
    };
    let mut value = match positional {
        true => Map::new(),
        false => Map::from_iter([("id".to_string(), Value::String(id.clone()))]),
    };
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
    let others = parsed.current_value();
    let mut others = others
        .iter()
        .filter_map(Value::as_object)
        .flat_map(Map::values);
    let others_have_id = others.any(|record| record.get("id").is_some());
    let added = match positional {
        true => append_positional_entry(&mut parsed, &value),
        false => append_data_entry(&mut parsed, &value),
    };
    let entry = added.ok_or("Unsupported data document shape")?;
    // A map's key is the ID already. Entries only repeat it if the others do.
    if let ([PathSegment::Key(_)], false) = (entry.path.as_slice(), others_have_id) {
        value.shift_remove("id");
        parsed
            .doc
            .delete(&[entry.path.clone(), vec!["id".into()]].concat());
    }
    // Written like form edits, so dates are dates where the format has them.
    for field in &collection.fields {
        if let Some(value) = value.get(&field.name) {
            let path = [entry.path.as_slice(), &[field.name.as_str().into()]].concat();
            parsed.doc.set_field(&path, field, value);
        }
    }
    let id = if positional { entry.id } else { id };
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
    replace_document(&group.path, &source, &content)?;
    Ok(id)
}

/// Writes a document that was just read, unless it's another by now.
fn replace_document(path: &str, source: &str, content: &str) -> Result<(), String> {
    match save_text_file(path, source, content)? {
        SaveOutcome::Conflict(_) => Err(format!("{path} changed in the meantime. Try again.")),
        SaveOutcome::Saved | SaveOutcome::Merged(_) => Ok(()),
    }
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
    replace_document(&file.path, &source, &content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_groups::data_group;
    use posto_core::project::data_files::data_collections;
    use posto_core::DataEntryRef;

    fn collections(files: &[(&str, &str)]) -> Vec<Collection> {
        let dir = tempfile::tempdir().expect("temp dir");
        for (path, content) in files {
            let path = dir.path().join("_data").join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
            std::fs::write(path, content).expect("file");
        }
        let root = dir.path().to_string_lossy().replace('\\', "/");
        data_collections(&root, "_data", &posto_backend::NativeIo).expect("readable")
    }

    fn shown(collection: &Collection, source: &str) -> Vec<(String, String)> {
        let group = data_group("/site", collection, source).expect("group");
        let entries = group.files.into_iter();
        entries
            .map(|file| (file.name, file.title.unwrap_or_default()))
            .collect()
    }

    fn pair(id: &str, title: &str) -> (String, String) {
        (id.into(), title.into())
    }

    #[test]
    fn data_files_are_collections_by_their_shape() {
        let authors = "ada:\n  name: Ada\n  url: /ada\nbob:\n  name: Bob\n";
        let settings = "hero:\n  title: Hi\nfooter:\n  year: 2024\n";
        let nav = "- label: Home\n  url: /\n- label: About\n  url: /about\n";
        let found = collections(&[
            ("authors.yml", authors),
            ("links.json", r#"[{"id": "a"}, {"id": "b"}]"#),
            ("menu.toml", "[[items]]\nslug = 'a'\n"),
            ("nav.yml", nav),
            ("site/settings.yml", settings),
            ("words.json", r#"["a", "b"]"#),
            ("broken.json", "{"),
        ]);
        let summary: Vec<_> = found
            .iter()
            .map(|entry| {
                let file = entry.data_file.as_ref().expect("data file");
                let place = file.positional == Some(true);
                (entry.name.as_str(), entry.kind, place, file.path.as_str())
            })
            .collect();
        use posto_core::EntryType::{Collection, File};
        assert_eq!(
            summary,
            [
                ("authors", Collection, false, "_data/authors.yml"),
                ("links", Collection, false, "_data/links.json"),
                ("menu", Collection, false, "_data/menu.toml"),
                ("nav", Collection, true, "_data/nav.yml"),
                ("site-settings", File, false, "_data/site/settings.yml"),
            ]
        );
        assert_eq!(
            shown(&found[0], authors),
            [pair("ada", "Ada"), pair("bob", "Bob")]
        );
        assert_eq!(
            shown(&found[3], nav),
            [pair("1", "Home"), pair("2", "About")]
        );
    }

    #[test]
    fn a_folder_of_many_data_files_has_no_collection_for_each() {
        let names: Vec<String> = (0..20).map(|n| format!("locales/{n}.yml")).collect();
        let files: Vec<_> = names.iter().map(|name| (name.as_str(), "a: b\n")).collect();
        assert_eq!(collections(&files), []);
        // Nor has a folder of them for each page.
        assert_eq!(collections(&[("comments/hello/1.yml", "by: Ada\n")]), []);
    }

    #[test]
    fn entries_are_added_and_removed_the_way_the_file_has_them() {
        let nav = "# Main menu\n- label: Home\n  url: /\n";
        let found = collections(&[("nav.yml", nav)]);
        let empty = data_group("/site", &found[0], nav).expect("group");
        let draft: Map<String, Value> = [("label".to_string(), "About".into())]
            .into_iter()
            .collect();
        let (id, added) = add_data_entry(nav, &empty, &found[0], Some(&draft)).expect("added");
        assert_eq!(id, "2");
        assert_eq!(
            added,
            "# Main menu\n- label: Home\n  url: /\n- label: \"About\"\n"
        );
        let file = data_group("/site", &found[0], &added).expect("group").files[1].clone();
        assert!(matches!(&file.data_entry, Some(DataEntryRef { id, .. }) if id == "2"));
        assert_eq!(remove_data_entry_from(&added, &file).expect("removed"), nav);

        // A map's key is the ID, so the entry doesn't repeat it.
        let authors = "ada:\n  name: Ada\nbob:\n  name: Bob\n";
        let found = collections(&[("authors.yml", authors)]);
        let group = data_group("/site", &found[0], authors).expect("group");
        let draft: Map<String, Value> = [("id", "cy"), ("name", "Cy")]
            .map(|(key, value)| (key.to_string(), value.into()))
            .into_iter()
            .collect();
        let (id, added) = add_data_entry(authors, &group, &found[0], Some(&draft)).expect("added");
        assert_eq!(id, "cy");
        assert_eq!(added, format!("{authors}cy:\n  name: \"Cy\"\n"));
    }
}
