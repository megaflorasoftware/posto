//! Saving an image library entry that may have changed since it was read: by a
//! pull, another window or another editor. Only the values that were edited are
//! written, into the file as it is now, so the rest of it stays.

use super::image_library_metadata::{edit_value_at_path, metadata_extension, value_at_path};
use posto_backend::fs::read_text_file_optional;
use posto_backend::save::{save_text_file, SaveOutcome};
use posto_core::document::EditableDoc;
use posto_core::frontmatter::SetOptions;
use posto_core::project::data_document::{
    data_document_format, delete_data_value, parse_data_document, serialize_data_document,
    set_data_value,
};
use posto_core::project::media_library::parse_image_library_metadata;
use posto_core::yaml::StringStyle;
use posto_core::PathSegment;
use serde_json::{Map, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntrySaved {
    Saved,
    /// Something else has one of the edited values now. Nothing was written.
    Conflict,
    /// The entry was deleted. Writing it would bring back one without an image.
    Gone,
}

/// What to do about a value that was changed here and elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Both {
    Ask,
    KeepOurs,
}

/// Values that were edited, by their path. `None` is one that was removed.
type Edits<'a> = Vec<(Vec<PathSegment>, Option<&'a Value>)>;

fn collect_edits<'a>(
    base: &Map<String, Value>,
    ours: &'a Map<String, Value>,
    folder: &[PathSegment],
    edits: &mut Edits<'a>,
) {
    let path = |key: &String| [folder, &[PathSegment::Key(key.clone())]].concat();
    for (key, value) in ours {
        match (base.get(key), value) {
            (Some(before), value) if before == value => {}
            (Some(Value::Object(before)), Value::Object(value)) => {
                collect_edits(before, value, &path(key), edits)
            }
            _ => edits.push((path(key), Some(value))),
        }
    }
    let removed = base.keys().filter(|key| !ours.contains_key(*key));
    edits.extend(removed.map(|key| (path(key), None)));
}

/// What a form should show once its entry was read again: the values `there`,
/// with the edits that were made to `base`.
pub fn with_edits(
    base: &Map<String, Value>,
    ours: &Map<String, Value>,
    there: &Map<String, Value>,
) -> Map<String, Value> {
    let mut edits = Vec::new();
    collect_edits(base, ours, &[], &mut edits);
    edits
        .into_iter()
        .fold(there.clone(), |values, (at, value)| {
            edit_value_at_path(&values, &at, value.cloned())
        })
}

/// The text of an entry's file, which holds `disk` now, with what changed from
/// `base` to `ours`. `None` when one of those values is another one there too.
pub fn edited_entry(
    path: &str,
    disk: &str,
    base: &Map<String, Value>,
    ours: &Map<String, Value>,
    both: Both,
) -> Result<Option<String>, String> {
    let unreadable = || format!("{path} has a mistake in it, so it wasn't saved. Fix it first.");
    let extension = metadata_extension(path)?;
    let format = data_document_format(path).ok_or_else(unreadable)?;
    let there = parse_image_library_metadata(disk, extension).ok_or_else(unreadable)?;
    let mut document = parse_data_document(disk, format);
    if document.error.is_some() {
        return Err(unreadable());
    }
    let mut edits = Vec::new();
    collect_edits(base, ours, &[], &mut edits);
    let (base, there) = (Value::Object(base.clone()), Value::Object(there));
    let mut changed = false;
    for (at, value) in edits {
        let now = value_at_path(&there, &at);
        if now == value {
            continue;
        }
        if both == Both::Ask && now != value_at_path(&base, &at) {
            return Ok(None);
        }
        changed = true;
        match value {
            // Without quotes, so that frameworks read an entry's dates as such.
            Some(value) => match &mut document.doc {
                EditableDoc::Yaml(yaml) => yaml.set(&at, value, StringStyle::Plain),
                _ => set_data_value(&mut document, &at, value, SetOptions::default()),
            },
            None => delete_data_value(&mut document, &at),
        }
    }
    Ok(Some(match changed {
        true => serialize_data_document(&document),
        false => disk.to_string(),
    }))
}

/// Saves an entry whose values were `base` before they were edited. Fails
/// without writing if its file can't be read or written. Blocks.
pub fn save_entry(
    path: &str,
    base: &Map<String, Value>,
    ours: &Map<String, Value>,
    both: Both,
) -> Result<EntrySaved, String> {
    let Some(disk) = read_text_file_optional(path.to_string())? else {
        return Ok(EntrySaved::Gone);
    };
    let Some(text) = edited_entry(path, &disk, base, ours, both)? else {
        return Ok(EntrySaved::Conflict);
    };
    if text == disk {
        return Ok(EntrySaved::Saved);
    }
    Ok(match save_text_file(path, &disk, &text)? {
        SaveOutcome::Conflict(_) => EntrySaved::Conflict,
        SaveOutcome::Saved | SaveOutcome::Merged(_) => EntrySaved::Saved,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ENTRY: &str = "# Taken in Bergen\nimage: ./a.jpg\nalt: Harbor # short\nwidth: 4\n";

    fn map(value: Value) -> Map<String, Value> {
        value.as_object().cloned().expect("map")
    }

    fn values() -> Map<String, Value> {
        map(json!({ "image": "./a.jpg", "alt": "Harbor", "width": 4 }))
    }

    fn with(changes: Value) -> Map<String, Value> {
        let mut values = values();
        values.extend(map(changes));
        values
    }

    #[test]
    fn writes_only_what_was_edited() {
        let ours = with(json!({ "width": 5, "credit": "Ada" }));
        let text = edited_entry("a.yml", ENTRY, &values(), &ours, Both::Ask).expect("text");
        assert_eq!(
            text.as_deref(),
            Some("# Taken in Bergen\nimage: ./a.jpg\nalt: Harbor # short\nwidth: 5\ncredit: Ada\n")
        );
        let mut ours = values();
        ours.shift_remove("width");
        let text = edited_entry("a.yml", ENTRY, &values(), &ours, Both::Ask).expect("text");
        assert_eq!(text.as_deref(), ENTRY.strip_suffix("width: 4\n"));
    }

    #[test]
    fn edits_go_on_top_of_what_was_read() {
        let ours = with(json!({ "alt": "The harbor" }));
        let there = with(json!({ "image": "./b.jpg", "width": 9 }));
        let shown = with_edits(&values(), &ours, &there);
        assert_eq!(
            Value::Object(shown),
            json!({ "image": "./b.jpg", "alt": "The harbor", "width": 9 })
        );
    }

    #[test]
    fn keeps_changes_from_outside_and_asks_about_the_same_value() {
        let dir = tempfile::tempdir().expect("temp dir");
        let file = dir.path().join("a.yml");
        let path = file.to_string_lossy().into_owned();
        let read = || std::fs::read_to_string(&file).expect("entry");
        let theirs = ENTRY.replace("width: 4", "width: 9");
        std::fs::write(&file, &theirs).expect("entry");

        // Right next to it, which a merge of lines would call a conflict.
        let ours = with(json!({ "alt": "The harbor" }));
        let saved = save_entry(&path, &values(), &ours, Both::Ask);
        assert_eq!(saved, Ok(EntrySaved::Saved));
        let both = theirs.replace("Harbor", "The harbor");
        assert_eq!(read(), both);

        let ours = with(json!({ "alt": "The harbor", "width": 5 }));
        let saved = save_entry(&path, &values(), &ours, Both::Ask);
        assert_eq!(saved, Ok(EntrySaved::Conflict));
        assert_eq!(read(), both);
        let saved = save_entry(&path, &values(), &ours, Both::KeepOurs);
        assert_eq!(saved, Ok(EntrySaved::Saved));
        assert_eq!(read(), both.replace("width: 9", "width: 5"));

        std::fs::write(&file, b"alt: Caf\xe9\n").expect("entry");
        assert!(save_entry(&path, &values(), &ours, Both::KeepOurs).is_err());
        std::fs::write(&file, "alt: [\n").expect("entry");
        assert!(save_entry(&path, &values(), &ours, Both::KeepOurs).is_err());
        assert_eq!(read(), "alt: [\n");
        std::fs::remove_file(&file).expect("removed");
        let saved = save_entry(&path, &values(), &ours, Both::Ask);
        assert_eq!(saved, Ok(EntrySaved::Gone));
        assert!(!file.exists());
    }
}
