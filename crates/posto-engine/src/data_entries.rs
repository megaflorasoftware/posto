//! Entries of a data document (an Astro file-loader collection, where one JSON,
//! YAML or TOML file holds many entries).
//!
//! What the sidebar and the open form know of the file can be out of date, so
//! everything here looks in the file as it is and changes the entry that was
//! meant, or nothing: see [`posto_core::project::entry_identity`].

use crate::date_values::js_trim;
use crate::form_model::writable;
use posto_backend::save::{formatted, merge, merge_over, save_formatted, SaveOutcome};
use posto_core::document::EditableDoc;
use posto_core::js::scalar_string;
use posto_core::project::data_document::{
    append_data_entry, append_positional_entry, collection_entries, data_document_format,
    data_entry_values, is_positional, parse_data_document, remove_data_entry,
    serialize_data_document, DataEntryLocator, DocumentFormat, ParsedDataDocument,
};
use posto_core::project::entry_identity::{find_entry, identify, NAMES};
use posto_core::project::entry_merge::{entry_edits, Both};
use posto_core::schema::filename::new_entry_values;
use posto_core::{Collection, DataEntryRef, DataFormat, Field, FileEntry, PathSegment};
use serde_json::{Map, Value};
use std::collections::HashSet;

/// The data-document parser's name for a collection's format.
pub fn document_format(format: DataFormat) -> DocumentFormat {
    match format {
        DataFormat::Json => DocumentFormat::Json,
        DataFormat::Yaml => DocumentFormat::Yaml,
        DataFormat::Toml => DocumentFormat::Toml,
    }
}

/// What to call an entry with these values: its ID, unless that's only its place
/// in a list.
pub fn data_entry_name(entry: &DataEntryRef, values: &Map<String, Value>) -> String {
    let title = entry_title(values, true).filter(|_| entry.identity.is_positional());
    title.unwrap_or(&entry.id).to_string()
}

/// What an entry's values call it, if anything.
pub(crate) fn entry_title(values: &Map<String, Value>, positional: bool) -> Option<&str> {
    let text = |key: &&str| values.get(*key).and_then(Value::as_str);
    match positional {
        // Its place in the list says nothing about it.
        true => {
            let first = || values.values().find_map(Value::as_str);
            NAMES.iter().find_map(text).or_else(first)
        }
        false => NAMES[..2].iter().find_map(text),
    }
}

/// The IDs an entry added to the document can't have.
fn taken_ids(collection: &Collection, parsed: &ParsedDataDocument) -> HashSet<String> {
    let entries = collection_entries(collection, parsed);
    let nested = entries.iter().any(|entry| entry.path.len() > 1);
    let mut taken: HashSet<String> = entries.into_iter().map(|entry| entry.id).collect();
    // Something else can have the key an entry would get.
    if let (false, Some(Value::Object(root))) = (nested, parsed.current_value()) {
        taken.extend(root.into_iter().map(|(key, _)| key));
    }
    taken
}

/// `untitled`, then `untitled-2`, `untitled-3`, ... until no entry has it.
fn next_id(taken: &HashSet<String>) -> String {
    let numbered = (2..).map(|index| format!("untitled-{index}"));
    std::iter::once("untitled".to_string())
        .chain(numbered)
        .find(|candidate| !taken.contains(candidate))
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

/// The key that a new entry gets its ID under: the one that the others have
/// theirs under. An ID that none of them has would be made up, so a file whose
/// entries can't be told apart takes no new ones.
fn id_key(
    collection: &Collection,
    parsed: &ParsedDataDocument,
    others: &[Map<String, Value>],
) -> Result<&'static str, String> {
    let entries = collection_entries(collection, parsed);
    let is_list = entries.iter().any(|entry| {
        let place = entry.path.last();
        matches!(place, Some(PathSegment::Index(_)))
    });
    if is_list && others.iter().all(|other| !has_id(other, "id")) {
        return Ok("slug");
    }
    let has_others = match parsed.current_value().unwrap_or_default() {
        Value::Array(items) => !items.is_empty(),
        Value::Object(map) => map.keys().any(|key| key != "$schema"),
        _ => false,
    };
    if others.is_empty() && has_others {
        let name = collection.label.as_ref().unwrap_or(&collection.name);
        return Err(format!(
            "Posto can't tell the entries of {name} apart, so it can't add one. Add it in a text \
             editor."
        ));
    }
    Ok("id")
}

fn has_id(entry: &Map<String, Value>, key: &str) -> bool {
    entry.get(key).is_some_and(|id| !id.is_null())
}

/// The entries of a document, wherever it keeps them.
fn siblings(parsed: &ParsedDataDocument, collection: &Collection) -> Vec<Map<String, Value>> {
    let entries = collection_entries(collection, parsed).into_iter();
    entries
        .filter_map(|entry| data_entry_values(parsed, &entry))
        .collect()
}

/// What a new entry starts with where no schema says: the text and lists that
/// all of the others have, empty, and a name where they have theirs.
fn values_like(others: &[Map<String, Value>]) -> Map<String, Value> {
    let untitled = || Value::String("Untitled".into());
    let shared = |key: &&String| others.iter().all(|other| other.contains_key(*key));
    let first = others.first().into_iter();
    let keys: Vec<&String> = first.flat_map(Map::keys).filter(shared).collect();
    let is_text = |key: &str| others.iter().all(|other| other[key].is_string());
    let texts = || {
        keys.iter()
            .filter(|key| *key != &"id" && *key != &"slug" && is_text(key))
    };
    let named = |name: &&str| texts().any(|key| key == name);
    let name = NAMES.into_iter().find(named);
    let name = name.or_else(|| Some(texts().next()?.as_str()));
    let Some(name) = name else {
        return Map::from_iter([("title".to_string(), untitled())]);
    };
    let value = |key: &str| match key {
        key if key == name => Some(untitled()),
        "id" | "slug" => None,
        key if is_text(key) => Some(Value::String(String::new())),
        key => others[0][key].is_array().then(|| Value::Array(Vec::new())),
    };
    let values = keys
        .iter()
        .filter_map(|key| Some((key.to_string(), value(key)?)));
    values.collect()
}

/// A new entry added to a data document's `source`, and the document's new
/// text. Without a draft the entry starts like any new one: see
/// [`new_entry_values`].
pub fn add_data_entry(
    source: &str,
    collection: &Collection,
    draft: Option<&Map<String, Value>>,
) -> Result<(DataEntryRef, String), String> {
    let data_file = collection
        .data_file
        .as_ref()
        .ok_or("Collection is not backed by a data document")?;
    let mut parsed = parse_data_document(source, document_format(data_file.format));
    if let Some(error) = parsed.error.clone() {
        return Err(error);
    }
    let before = parsed.current_value().unwrap_or_default();
    let positional = is_positional(collection);
    let taken = taken_ids(collection, &parsed);
    let others_have = siblings(&parsed, collection);
    let requested = match positional {
        true => String::new(),
        false => requested_id(draft),
    };
    if taken.contains(&requested) {
        return Err(format!("An entry named {requested} already exists"));
    }
    let id = if requested.is_empty() {
        next_id(&taken)
    } else {
        requested.clone()
    };
    let id_key = if positional {
        None
    } else {
        Some(id_key(collection, &parsed, &others_have)?)
    };
    let mut value: Map<String, Value> = id_key
        .map(|key| (key.to_string(), Value::String(id.clone())))
        .into_iter()
        .collect();
    let starting = || match collection.fields.is_empty() {
        true => values_like(&others_have),
        false => new_entry_values("", collection),
    };
    let mut given = draft.cloned().unwrap_or_else(starting);
    if requested.is_empty() {
        given.shift_remove("id");
        if let Some(key) = id_key {
            given.shift_remove(key);
        }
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
    let mut others = before.as_object().into_iter().flat_map(Map::values);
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
    write_fields(&mut parsed.doc, &entry.path, &collection.fields, &value);
    // A document refuses what it can't write.
    if without(&parsed, &entry.path) != Some(before) {
        return Err("Posto can't add an entry to this file. Add it in a text editor".to_string());
    }
    let identity = identify(&parsed, std::slice::from_ref(&entry), positional);
    let created = DataEntryRef {
        collection: collection.name.clone(),
        id: entry.id,
        path: entry.path,
        format: data_file.format,
        identity: identity.into_iter().next().unwrap_or_default(),
    };
    Ok((created, serialize_data_document(&parsed)))
}

/// Writes an entry's values like form edits, so dates are dates where the
/// format has them.
pub(crate) fn write_fields(
    doc: &mut EditableDoc,
    entry: &[PathSegment],
    fields: &[Field],
    values: &Map<String, Value>,
) {
    for field in fields {
        if let Some(value) = values.get(&field.name) {
            let path = [entry, &[field.name.as_str().into()]].concat();
            doc.set_field(&path, field, value);
        }
    }
}

/// All of the document but the entry at `path`; `None` when it isn't there.
fn without(parsed: &ParsedDataDocument, path: &[PathSegment]) -> Option<Value> {
    let mut root = parsed.current_value()?;
    let (last, list) = path.split_last()?;
    let list = list.iter().try_fold(&mut root, |value, segment| {
        value.get_mut(match segment {
            PathSegment::Key(key) => key.as_str(),
            PathSegment::Index(_) => return None,
        })
    })?;
    match (list, last) {
        (Value::Array(items), PathSegment::Index(index)) if *index < items.len() => {
            items.remove(*index);
        }
        (Value::Object(map), PathSegment::Key(key)) => {
            map.shift_remove(key)?;
        }
        _ => return None,
    }
    Some(root)
}

/// Adds an entry to the collection's data document at `path`. Blocks.
pub fn create_data_document_entry(
    path: &str,
    collection: &Collection,
    draft: Option<&Map<String, Value>>,
) -> Result<DataEntryRef, String> {
    use posto_backend::fs;
    if collection.data_file.is_none() {
        return Err("Collection is not backed by a data document".to_string());
    }
    let source = fs::read_text_file(path.to_string())?;
    let (entry, content) = add_data_entry(&source, collection, draft)?;
    replace_document(path, &source, &formatted(path, content))?;
    Ok(entry)
}

/// Writes a document that was just read, unless it's another by now. Merging
/// lines could put what's written in another entry.
pub(crate) fn replace_document(path: &str, source: &str, content: &str) -> Result<(), String> {
    use posto_backend::fs;
    if fs::read_text_file(path.to_string())? != source {
        return Err(format!("{path} changed in the meantime. Try again."));
    }
    fs::write_text_file(path.to_string(), content.to_string())
}

/// The data document without `file`'s entry, wherever that is in it now.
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
    let found = find_entry(&parsed, entry).map_err(|problem| {
        let name = file.title.as_ref().unwrap_or(&entry.id);
        format!("{} Nothing was deleted.", problem.message(name, &file.path))
    })?;
    let expected = without(&parsed, &found.path);
    let locator = DataEntryLocator {
        id: found.id,
        path: found.path,
    };
    remove_data_entry(&mut parsed, &locator);
    if parsed.current_value() != expected {
        return Err("Posto can't delete this entry. Delete it in a text editor".to_string());
    }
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
    replace_document(&file.path, &source, &formatted(&file.path, content))
}

/// A data document with changes from both sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MergedDocument {
    pub text: String,
    /// An edited entry isn't in the file any more, so that edit isn't either.
    pub gone: bool,
}

/// What `disk` has, with the edits that made `ours` of `base` in the entries
/// they were made in. `None` when there's something to ask.
pub fn merge_data_documents(
    base: &str,
    ours: &str,
    disk: &str,
    entry: &DataEntryRef,
    both: Both,
) -> Option<MergedDocument> {
    let parse = |text: &str| parse_data_document(text, document_format(entry.format));
    let [old, new, there] = [base, ours, disk].map(parse);
    let lines = match both {
        Both::Ask => merge(base, ours, disk),
        Both::KeepOurs => Some(merge_over(base, ours, disk)),
    };
    let Some(edits) = entry_edits([&old, &new, &there], entry, both) else {
        // The file was edited as text, and is merged like any other.
        let lines = lines.filter(|_| both == Both::KeepOurs);
        return lines.map(|text| MergedDocument { text, gone: false });
    };
    let merged = edits.apply(&new, &there)?;
    // Lines have what isn't a value too, such as comments. They only have to
    // come out the same.
    let same = |text: &String| parse(text).current_value() == merged.current_value();
    let text = match lines.filter(same) {
        Some(lines) => lines,
        None => {
            // What's there beside the edited values would be lost.
            let is_all = edits.apply(&new, &old);
            let is_all = is_all.is_some_and(|all| serialize_data_document(&all) == ours);
            if both == Both::Ask && !is_all {
                return None;
            }
            serialize_data_document(&merged)
        }
    };
    Some(MergedDocument {
        text,
        gone: edits.gone,
    })
}

/// The entry that a data file is as a whole, for its versions to be merged by
/// what they say: two that are merged by line can say something else, or
/// nothing. `None` for any other file, and for one that isn't an object.
pub(crate) fn whole_entry(path: &str, versions: [&str; 2]) -> Option<DataEntryRef> {
    let format = match data_document_format(path)? {
        DocumentFormat::Json => DataFormat::Json,
        DocumentFormat::Yaml => DataFormat::Yaml,
        DocumentFormat::Toml => DataFormat::Toml,
    };
    let is_object = |text: &str| {
        let parsed = parse_data_document(text, document_format(format));
        parsed
            .current_value()
            .is_some_and(|value| value.is_object())
    };
    versions.into_iter().all(is_object).then(|| DataEntryRef {
        collection: String::new(),
        id: String::new(),
        path: Vec::new(),
        format,
        identity: Default::default(),
    })
}

/// Saves a data document edited from `base`, as [`save_formatted`] does. Blocks.
pub fn save_data_document(
    path: &str,
    base: &str,
    content: &str,
    entry: &DataEntryRef,
) -> Result<SaveOutcome, String> {
    let disk = match posto_backend::fs::read_text_file(path.to_string()) {
        Ok(disk) if disk != base && disk != content => disk,
        _ => return save_formatted(path, base, content),
    };
    match merge_data_documents(base, content, &disk, entry, Both::Ask) {
        Some(MergedDocument { text, .. }) => {
            let text = formatted(path, text);
            replace_document(path, &disk, &text)?;
            Ok(SaveOutcome::Merged(text))
        }
        None => Ok(SaveOutcome::Conflict(disk)),
    }
}

/// The same, when there's no one to ask. Returns what the file has now, unless
/// that's exactly `content`. Blocks.
pub fn save_data_document_over(
    path: &str,
    base: &str,
    content: &str,
    entry: &DataEntryRef,
) -> Result<Option<MergedDocument>, String> {
    let disk = match save_data_document(path, base, content, entry)? {
        SaveOutcome::Saved => return Ok(None),
        SaveOutcome::Formatted(text) | SaveOutcome::Merged(text) => {
            return Ok(Some(MergedDocument { text, gone: false }))
        }
        SaveOutcome::Conflict(disk) => disk,
    };
    let mut merged = merge_data_documents(base, content, &disk, entry, Both::KeepOurs)
        .ok_or_else(|| format!("{path} can't take these edits."))?;
    merged.text = formatted(path, merged.text);
    replace_document(path, &disk, &merged.text)?;
    Ok(Some(merged))
}

pub(crate) fn gone_message(path: &str) -> String {
    let file = path.rsplit('/').next().unwrap_or(path);
    format!("An entry you edited isn't in {file} any more, so that edit wasn't saved.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::file_groups::data_group;
    use posto_core::project::data_files::data_collections;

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
        let alike: Vec<_> = names.iter().map(|name| (name.as_str(), "a: b\n")).collect();
        let found = collections(&alike);
        assert_eq!(found.len(), 1);
        assert_eq!((&*found[0].name, &found[0].data_file), ("locales", &None));
        let texts: Vec<String> = (0..20).map(|n| format!("a{n}: b\n")).collect();
        let files = names.iter().zip(&texts);
        let files: Vec<_> = files.map(|(name, text)| (&**name, &**text)).collect();
        assert_eq!(collections(&files), []);
        // Nor has a folder of them for each page.
        assert_eq!(collections(&[("comments/hello/1.yml", "by: Ada\n")]), []);
    }

    #[test]
    fn entries_are_added_and_removed_the_way_the_file_has_them() {
        let nav = "# Main menu\n- label: Home\n  url: /\n";
        let found = collections(&[("nav.yml", nav)]);
        let draft: Map<String, Value> = [("label".to_string(), "About".into())]
            .into_iter()
            .collect();
        let (entry, added) = add_data_entry(nav, &found[0], Some(&draft)).expect("added");
        assert_eq!(entry.id, "2");
        assert_eq!(
            added,
            "# Main menu\n- label: Home\n  url: /\n- label: \"About\"\n"
        );
        let file = data_group("/site", &found[0], &added).expect("group").files[1].clone();
        assert!(matches!(&file.data_entry, Some(DataEntryRef { id, .. }) if id == "2"));
        assert_eq!(remove_data_entry_from(&added, &file).expect("removed"), nav);

        // Without a schema, a new one starts like its neighbours.
        let people = "- name: Ada\n  url: /ada\n  tags: [x]\n- url: /bob\n  name: Bob\n  age: 3\n  tags: []\n";
        let found = collections(&[("people.yml", people)]);
        let (_, added) = add_data_entry(people, &found[0], None).expect("added");
        assert_eq!(
            added,
            format!("{people}- name: \"Untitled\"\n  url: \"\"\n  tags: []\n")
        );
        let icons = "- src: /a.png\n";
        let found = collections(&[("icons.yml", icons)]);
        let (_, added) = add_data_entry(icons, &found[0], None).expect("added");
        assert_eq!(added, format!("{icons}- src: \"Untitled\"\n"));

        // A map's key is the ID, so the entry doesn't repeat it.
        let authors = "ada:\n  name: Ada\nbob:\n  name: Bob\n";
        let found = collections(&[("authors.yml", authors)]);
        let draft: Map<String, Value> = [("id", "cy"), ("name", "Cy")]
            .map(|(key, value)| (key.to_string(), value.into()))
            .into_iter()
            .collect();
        let (entry, added) = add_data_entry(authors, &found[0], Some(&draft)).expect("added");
        assert_eq!(entry.id, "cy");
        assert_eq!(added, format!("{authors}cy:\n  name: \"Cy\"\n"));
    }
}
