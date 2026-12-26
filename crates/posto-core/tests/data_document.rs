//! Port of `packages/core/test/data-document.test.ts`, plus data documents
//! edited the way scripts/golden/yaml.mjs edits them with the TypeScript.

use posto_core::frontmatter::SetOptions;
use posto_core::project::data_document::{
    append_data_entry, append_data_list_item, data_document_entries, data_entry_values,
    delete_data_value, move_data_list_item, parse_data_document, remove_data_entry,
    remove_data_list_item, serialize_data_document, set_data_value, DataEntryLocator,
    DocumentFormat, ParsedDataDocument,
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
        DocumentFormat::Json,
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
        DocumentFormat::Yaml,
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
        data_document_entries(&parse_data_document(&source, DocumentFormat::Yaml)).len(),
        2
    );
}

#[test]
fn round_trips_toml_keyed_records() {
    let mut toml = parse_data_document(
        "[one]\ntitle = \"One\"\n\n[two]\ntitle = \"Two\"\n",
        DocumentFormat::Toml,
    );
    assert_eq!(ids(&toml), "one,two");
    let one = data_document_entries(&toml).remove(0);
    set_data_value(
        &mut toml,
        &with(&one.path, &[key("title")]),
        &json!("Updated"),
        SetOptions::default(),
    );
    let reread = parse_data_document(&serialize_data_document(&toml), DocumentFormat::Toml);
    assert_eq!(
        data_entry_values(&reread, &one).unwrap()["title"],
        "Updated"
    );
}

#[test]
fn round_trips_toml_arrays_of_tables() {
    let mut toml = parse_data_document(
        "[[authors]]\nid = \"one\"\ntitle = \"One\"\n\n[[authors]]\nid = \"two\"\ntitle = \"Two\"\n",
        DocumentFormat::Toml,
    );
    assert_eq!(ids(&toml), "one,two");
    append_data_entry(
        &mut toml,
        &record(json!({ "id": "three", "title": "Three" })),
    );
    let reread = parse_data_document(&serialize_data_document(&toml), DocumentFormat::Toml);
    assert_eq!(data_document_entries(&reread).len(), 3);
}

#[test]
fn toml_keeps_comments_and_untouched_formatting() {
    let source =
        "# people\n[[authors]]\nid = \"one\" # first\ncount = 1_000\n\n[[authors]]\nid = 'two'\n";
    let mut toml = parse_data_document(source, DocumentFormat::Toml);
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

/// The TypeScript wrote all of the file anew, which laid it out differently and
/// rounded numbers that JavaScript can't hold.
#[test]
fn json_keeps_what_is_not_edited() {
    let source = "[\n\t{ \"id\": \"a\", \"n\": 1234567890123456789, \"b\": 1.50 },\n\t{ \"id\": \"b\", \"big\": [1e21, 0.10] }\n]";
    let mut doc = parse_data_document(source, DocumentFormat::Json);
    let entries = data_document_entries(&doc);
    let title = with(&entries[1].path, &[key("title")]);
    set_data_value(&mut doc, &title, &json!("B"), SetOptions::default());
    let written = serialize_data_document(&doc);
    assert!(written.starts_with(&source[..source.find("0.10] }").unwrap()]));
    assert!(written.contains("\"title\": \"B\""), "{written}");
    remove_data_entry(&mut doc, &entries[1]);
    assert_eq!(
        serialize_data_document(&doc),
        "[\n\t{ \"id\": \"a\", \"n\": 1234567890123456789, \"b\": 1.50 }\n]"
    );
}

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/yaml.json")).expect("golden/yaml.json parses")
}

fn format(name: &str) -> DocumentFormat {
    match name {
        "json" => DocumentFormat::Json,
        "yaml" => DocumentFormat::Yaml,
        _ => DocumentFormat::Toml,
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
        let nested_yaml = fmt == DocumentFormat::Yaml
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
            // These edit the original text, where the TypeScript writes all of
            // it anew, so only what it means matches.
            DocumentFormat::Json | DocumentFormat::Toml => {}
            DocumentFormat::Yaml => {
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
        }
    }
}

/// Each edit of each format, on a file whose last line has no line break and
/// on the same one with it.
#[test]
fn files_end_as_they_did() {
    let yaml = "- id: a\n  n: 1\n- id: b\n  n: 2";
    let cases = [
        (DocumentFormat::Yaml, yaml.to_string()),
        (DocumentFormat::Yaml, yaml.replace('\n', "\r\n")),
        (DocumentFormat::Yaml, "a: {n: 1}\nb: {n: 2} # last".into()),
        (
            DocumentFormat::Yaml,
            "a:\n  n: 1\nb:\n  n: 2\n  l:\n    - x".into(),
        ),
        (
            DocumentFormat::Json,
            "{\n  \"a\": {\"n\": 1},\n  \"b\": {\"n\": 2}\n}".into(),
        ),
        (
            DocumentFormat::Json,
            "[{\"id\": \"a\"}, {\"id\": \"b\", \"n\": 2}]".into(),
        ),
        (DocumentFormat::Toml, "[a]\nn = 1\n\n[b]\nn = 2".into()),
        (
            DocumentFormat::Toml,
            "[[x]]\nid = \"a\"\r\n\r\n[[x]]\r\nid = \"b\"\r\nn = 2".into(),
        ),
    ];
    type Change = fn(&mut ParsedDataDocument, &DataEntryLocator);
    let changes: [(&str, Change); 5] = [
        ("nothing", |_, _| {}),
        ("a value", |doc, last| {
            set_data_value(
                doc,
                &with(&last.path, &[key("n")]),
                &json!(3),
                SetOptions::default(),
            );
        }),
        ("a new key", |doc, last| {
            let path = with(&last.path, &[key("more")]);
            set_data_value(doc, &path, &json!({ "x": ["y"] }), SetOptions::default());
        }),
        ("a new entry", |doc, _| {
            append_data_entry(doc, &record(json!({ "id": "c", "n": 3 })));
        }),
        ("the last entry", |doc, last| remove_data_entry(doc, last)),
    ];
    for (format, open) in cases {
        let newline = if open.contains("\r\n") { "\r\n" } else { "\n" };
        for (what, change) in changes {
            let written = |source: &str| {
                let mut doc = parse_data_document(source, format);
                let last = data_document_entries(&doc).pop().unwrap();
                change(&mut doc, &last);
                let text = serialize_data_document(&doc);
                let reread = parse_data_document(&text, format).current_value();
                assert_eq!(reread, doc.current_value(), "{what} of {source:?}");
                text
            };
            let text = written(&open);
            assert!(!text.ends_with('\n'), "{what} of {open:?}: {text:?}");
            assert_eq!(
                written(&format!("{open}{newline}")).trim_end(),
                text.trim_end(),
                "{what} of {open:?}"
            );
            let closed = written(&format!("{open}{newline}"));
            assert!(closed.ends_with(newline), "{what} of {open:?}: {closed:?}");
        }
    }
}

/// Without its line break, the text would be another.
#[test]
fn a_line_break_that_belongs_to_a_value_stays() {
    let mut doc = parse_data_document("a: 1\nb: x", DocumentFormat::Yaml);
    let path = [key("b")];
    set_data_value(&mut doc, &path, &json!("one\ntwo\n"), SetOptions::default());
    let text = serialize_data_document(&doc);
    let reread = parse_data_document(&text, DocumentFormat::Yaml);
    assert_eq!(reread.doc.get(&path), Some(json!("one\ntwo\n")), "{text:?}");
    let source = "a: 1\nb: |\n  one";
    let mut doc = parse_data_document(source, DocumentFormat::Yaml);
    set_data_value(&mut doc, &[key("a")], &json!(2), SetOptions::default());
    assert_eq!(serialize_data_document(&doc), source.replace('1', "2"));
}
