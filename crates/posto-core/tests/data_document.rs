//! Port of `packages/core/test/data-document.test.ts`, plus data documents
//! edited the way scripts/golden/yaml.mjs edits them with the TypeScript.

use posto_core::pagescms::frontmatter::SetOptions;
use posto_core::project::data_document::{
    append_data_entry, append_data_list_item, data_document_entries, data_entry_values,
    delete_data_value, move_data_list_item, parse_data_document, remove_data_entry,
    remove_data_list_item, serialize_data_document, set_data_value, DataDocumentFormat,
    DataEntryLocator, ParsedDataDocument,
};
use posto_core::PathSegment;
use serde_json::{json, Map, Value};

fn key(text: &str) -> PathSegment {
    PathSegment::Key(text.into())
}

fn with(path: &[PathSegment], rest: &[PathSegment]) -> Vec<PathSegment> {
    path.iter().chain(rest).cloned().collect()
}

fn ids(parsed: &ParsedDataDocument) -> String {
    data_document_entries(parsed)
        .into_iter()
        .map(|entry| entry.id)
        .collect::<Vec<_>>()
        .join(",")
}

fn record(value: Value) -> Map<String, Value> {
    value.as_object().cloned().expect("an object")
}

#[test]
fn edits_appends_and_removes_json_array_entries() {
    let mut json = parse_data_document(
        "[{\"id\":\"one\",\"title\":\"One\"}]\n",
        DataDocumentFormat::Json,
    );
    let entry = data_document_entries(&json).remove(0);
    assert_eq!(entry.id, "one");
    assert_eq!(entry.path, vec![PathSegment::Index(0)]);
    set_data_value(
        &mut json,
        &with(&entry.path, &[key("title")]),
        &json!("Updated"),
        SetOptions::default(),
    );
    set_data_value(
        &mut json,
        &with(&entry.path, &[key("profile"), key("name")]),
        &json!("Nested"),
        SetOptions::default(),
    );
    let values = data_entry_values(&json, &entry).expect("entry values");
    assert!(
        values["profile"].is_object(),
        "missing object paths materialize"
    );
    let added = append_data_entry(&mut json, &record(json!({ "id": "two", "title": "Two" })));
    assert_eq!(added.map(|a| a.id).as_deref(), Some("two"));
    let written: Value = serde_json::from_str(&serialize_data_document(&json)).unwrap();
    assert_eq!(written.as_array().map(Vec::len), Some(2));
    remove_data_entry(&mut json, &entry);
    assert_eq!(ids(&json), "two");
}

#[test]
fn preserves_comments_across_yaml_edits() {
    let mut yaml = parse_data_document(
        "# authors\n- id: one\n  title: One # keep me\n",
        DataDocumentFormat::Yaml,
    );
    let entry = data_document_entries(&yaml).remove(0);
    set_data_value(
        &mut yaml,
        &with(&entry.path, &[key("title")]),
        &json!("Updated"),
        SetOptions::default(),
    );
    append_data_entry(&mut yaml, &record(json!({ "id": "two", "title": "Two" })));
    let source = serialize_data_document(&yaml);
    assert!(source.contains("# authors"));
    assert_eq!(
        data_document_entries(&parse_data_document(&source, DataDocumentFormat::Yaml)).len(),
        2
    );
}

#[test]
fn round_trips_toml_keyed_records() {
    let mut toml = parse_data_document(
        "[one]\ntitle = \"One\"\n\n[two]\ntitle = \"Two\"\n",
        DataDocumentFormat::Toml,
    );
    assert_eq!(ids(&toml), "one,two");
    let one = data_document_entries(&toml).remove(0);
    set_data_value(
        &mut toml,
        &with(&one.path, &[key("title")]),
        &json!("Updated"),
        SetOptions::default(),
    );
    let reread = parse_data_document(&serialize_data_document(&toml), DataDocumentFormat::Toml);
    assert_eq!(
        data_entry_values(&reread, &one).unwrap()["title"],
        "Updated"
    );
}

#[test]
fn round_trips_toml_arrays_of_tables() {
    let mut toml = parse_data_document(
        "[[authors]]\nid = \"one\"\ntitle = \"One\"\n\n[[authors]]\nid = \"two\"\ntitle = \"Two\"\n",
        DataDocumentFormat::Toml,
    );
    assert_eq!(ids(&toml), "one,two");
    append_data_entry(
        &mut toml,
        &record(json!({ "id": "three", "title": "Three" })),
    );
    let reread = parse_data_document(&serialize_data_document(&toml), DataDocumentFormat::Toml);
    assert_eq!(data_document_entries(&reread).len(), 3);
}

#[test]
fn toml_keeps_comments_and_untouched_formatting() {
    let source =
        "# people\n[[authors]]\nid = \"one\" # first\ncount = 1_000\n\n[[authors]]\nid = 'two'\n";
    let mut toml = parse_data_document(source, DataDocumentFormat::Toml);
    set_data_value(
        &mut toml,
        &[key("authors"), PathSegment::Index(1), key("title")],
        &json!("Two"),
        SetOptions::default(),
    );
    let written = serialize_data_document(&toml);
    assert_eq!(
        written,
        "# people\n[[authors]]\nid = \"one\" # first\ncount = 1_000\n\n[[authors]]\nid = 'two'\ntitle = \"Two\"\n"
    );
}

#[test]
fn json_writes_like_json_stringify() {
    let mut doc = parse_data_document(
        "{\"b\": 1.50, \"2\": [], \"a\": {\"x\": 1e21, \"y\": \"é\\n\"}}",
        DataDocumentFormat::Json,
    );
    set_data_value(&mut doc, &[key("c")], &json!(0.1), SetOptions::default());
    assert_eq!(
        serialize_data_document(&doc),
        "{\n  \"2\": [],\n  \"b\": 1.5,\n  \"a\": {\n    \"x\": 1e+21,\n    \"y\": \"é\\n\"\n  },\n  \"c\": 0.1\n}\n"
    );
}

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/yaml.json")).expect("golden/yaml.json parses")
}

fn format(name: &str) -> DataDocumentFormat {
    match name {
        "json" => DataDocumentFormat::Json,
        "yaml" => DataDocumentFormat::Yaml,
        _ => DataDocumentFormat::Toml,
    }
}

fn locators(value: &Value) -> Vec<DataEntryLocator> {
    serde_json::from_value(value.clone()).expect("locators")
}

/// Replays the steps in scripts/golden/yaml.mjs's `dataCase`.
#[test]
fn data_documents_match_the_typescript() {
    for case in golden()["data"].as_array().unwrap() {
        let source = case["source"].as_str().unwrap();
        let fmt = format(case["format"].as_str().unwrap());
        let mut parsed = parse_data_document(source, fmt);
        assert_eq!(
            parsed.error.is_some(),
            case["error"].as_bool().unwrap(),
            "{source:?}"
        );
        assert_eq!(
            data_document_entries(&parsed),
            locators(&case["entries"]),
            "{source:?}"
        );
        if parsed.error.is_some() {
            continue;
        }
        assert_eq!(
            parsed.current_value().as_ref(),
            Some(&case["value"]),
            "{source:?}"
        );
        let entries = data_document_entries(&parsed);
        if let Some(first) = entries.first() {
            let p = |rest: &[PathSegment]| with(&first.path, rest);
            set_data_value(
                &mut parsed,
                &p(&[key("title")]),
                &json!("Updated"),
                SetOptions::default(),
            );
            set_data_value(
                &mut parsed,
                &p(&[key("profile"), key("name")]),
                &json!("Nested"),
                SetOptions::default(),
            );
            append_data_list_item(&mut parsed, &p(&[key("tags")]), &json!("t1"));
            append_data_list_item(&mut parsed, &p(&[key("tags")]), &json!("t2"));
            move_data_list_item(&mut parsed, &p(&[key("tags")]), 0, 1);
            remove_data_list_item(&mut parsed, &p(&[key("tags")]), 1);
            delete_data_value(&mut parsed, &p(&[key("profile")]));
        }
        let added = append_data_entry(
            &mut parsed,
            &record(json!({ "id": "three", "title": "Three" })),
        );
        let expected_added: Option<DataEntryLocator> =
            serde_json::from_value(case["added"].clone()).unwrap();
        let nested_yaml = fmt == DataDocumentFormat::Yaml
            && expected_added.as_ref().is_some_and(|a| a.path.len() == 2);
        if nested_yaml {
            // The TypeScript points at the item before the new one here.
            let mut fixed = expected_added.clone().unwrap();
            if let Some(PathSegment::Index(index)) = fixed.path.last_mut() {
                *index += 1;
            }
            assert_eq!(added, Some(fixed), "{source:?}");
        } else {
            assert_eq!(added, expected_added, "{source:?}");
        }
        assert_eq!(
            parsed.current_value().as_ref(),
            Some(&case["after_append"]),
            "{source:?}"
        );
        let output = serialize_data_document(&parsed);
        match fmt {
            DataDocumentFormat::Json => assert_eq!(output, case["output"].as_str().unwrap()),
            // TOML is merged into the original text, so only its meaning
            // matches smol-toml's output.
            DataDocumentFormat::Toml => {}
            DataDocumentFormat::Yaml => {
                let npm = case["output"].as_str().unwrap();
                if source.contains('#') {
                    // npm `yaml` drops the comment on an edited line.
                    assert!(output.contains("# keep me") && output.contains("# authors"));
                } else {
                    assert_eq!(output, npm, "{source:?}");
                }
            }
        }
        assert_eq!(
            data_document_entries(&parse_data_document(&output, fmt)),
            locators(&case["entries_after"]),
            "{source:?}"
        );
        if let Some(first) = entries.first() {
            remove_data_entry(&mut parsed, first);
            assert_eq!(
                parsed.current_value().as_ref(),
                Some(&case["after_remove"]),
                "{source:?}"
            );
            if fmt == DataDocumentFormat::Json {
                assert_eq!(
                    serialize_data_document(&parsed),
                    case["output_after_remove"].as_str().unwrap()
                );
            }
        }
    }
}
