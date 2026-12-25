//! Replays the edits recorded by `scripts/golden/forms.mjs` (the real
//! TypeScript form editors) through `Form` and `new_file`, and checks every
//! write byte for byte.

use posto_core::frontmatter::{parse_file, FrontmatterFormat};
use posto_core::project::data_document::{
    data_document_entries, data_entry_values, parse_data_document,
};
use posto_core::schema::matching::match_collection_for_dir;
use posto_core::{Collection, DataEntryRef, FileEntry, FileGroup, PathSegment, SiteConfig};
use posto_engine::data_entries::document_format;
use posto_engine::form::{Form, FormChange};
use posto_engine::new_file::{build_new_file, new_entry_file, rename_target_for_content};
use serde_json::{Map, Value};

const GOLDEN: &str = include_str!("golden/forms.json");

fn path(value: &Value) -> Vec<PathSegment> {
    serde_json::from_value(value.clone()).expect("path")
}

fn config(case: &Value) -> SiteConfig {
    serde_json::from_value(case["config"].clone()).expect("config")
}

fn entry(case: &Value) -> Option<Collection> {
    let name = case["collection"].as_str()?;
    let config = config(case);
    let entry = config
        .content
        .iter()
        .find(|entry| entry.name == name)
        .expect("collection");
    let mut raw = serde_json::to_value(entry).expect("entry");
    for key in ["fieldSchemas", "dataFile"] {
        if let Some(extra) = case.get(key) {
            raw[key] = extra.clone();
        }
    }
    Some(serde_json::from_value(raw).expect("entry with extras"))
}

/// What a file says, ignoring formatting: the frontmatter's values and the
/// body, or every data entry's values.
fn meaning(case: &Value, content: &str) -> Value {
    match case.get("dataFile") {
        Some(data_file) => {
            let format: posto_core::DataFormat =
                serde_json::from_value(data_file["format"].clone()).expect("format");
            let parsed = parse_data_document(content, document_format(format));
            assert_eq!(parsed.error, None);
            Value::Array(
                data_document_entries(&parsed)
                    .iter()
                    .map(|locator| {
                        Value::Object(data_entry_values(&parsed, locator).unwrap_or_default())
                    })
                    .collect(),
            )
        }
        None => {
            let parsed = parse_file(content);
            serde_json::json!([parsed.doc.to_value(), parsed.body])
        }
    }
}

fn apply(form: &mut Form, op: &Value) -> Option<FormChange> {
    let at = || path(&op["path"]);
    let index = |key: &str| op[key].as_u64().expect("index") as usize;
    match op["op"].as_str().expect("op") {
        "text" => form.set_text(&at(), op["text"].as_str().expect("text")),
        "edit" => form.edit(
            &at(),
            Some(op["value"].clone()).filter(|value| !value.is_null()),
        ),
        "date" => form.set_date(&at(), op["input"].as_str().expect("input")),
        "append" => form.list_append(&at()),
        "appendValue" => form.list_append_value(&at(), op["value"].clone()),
        "remove" => form.list_remove(&at(), index("index")),
        "move" => form.list_move(&at(), index("from"), index("to")),
        "body" => form.edit_body(op["text"].as_str().expect("text")),
        "sync" => {
            form.sync(op["content"].as_str().expect("content"));
            None
        }
        other => panic!("unknown op {other}"),
    }
}

#[test]
fn form_edits_write_what_the_typescript_writes() {
    let golden: Value = serde_json::from_str(GOLDEN).expect("golden");
    let cases = golden["forms"].as_array().expect("forms");
    assert!(cases.len() >= 10);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let file_path = case["path"].as_str().expect("path");
        let content = case["content"].as_str().expect("content");
        let entry = entry(case);
        let mut form = match case.get("entryId") {
            Some(id) => {
                let entry = entry.expect("data collection");
                let data_file = entry.data_file.clone().expect("data file");
                let data_entry = DataEntryRef {
                    collection: entry.name.clone(),
                    id: id.as_str().expect("id").to_string(),
                    path: path(&case["entryPath"]),
                    format: data_file.format,
                };
                Form::data(file_path, content, entry, data_entry)
            }
            None => Form::frontmatter(file_path, content, entry),
        };
        let ops = case["ops"].as_array().expect("ops");
        let results = case["results"].as_array().expect("results");
        assert_eq!(ops.len(), results.len());
        for (step, (op, expected)) in ops.iter().zip(results).enumerate() {
            let change = apply(&mut form, op);
            let expected = (!expected.is_null()).then(|| FormChange {
                content: expected["content"].as_str().expect("content").to_string(),
                valid: expected["valid"].as_bool().expect("valid"),
            });
            if case["exact"] == Value::Bool(false) {
                // npm `yaml` reformats bytes the port leaves alone on
                // purpose; the values and body must still agree.
                let (Some(change), Some(expected)) = (&change, &expected) else {
                    assert_eq!(change, expected, "{name}, step {step}: {op}");
                    continue;
                };
                assert_eq!(
                    meaning(case, &change.content),
                    meaning(case, &expected.content),
                    "{name}, step {step}: {op}"
                );
                assert_eq!(change.valid, expected.valid, "{name}, step {step}: {op}");
                assert_ne!(
                    change.content, expected.content,
                    "{name} is exact now; drop the flag"
                );
            } else {
                assert_eq!(change, expected, "{name}, step {step}: {op}");
            }
            if let Some(change) = &change {
                // The app feeds every write back, as the TypeScript does.
                form.sync(&change.content);
            }
        }
    }
}

#[test]
fn new_files_match_the_typescript() {
    let golden: Value = serde_json::from_str(GOLDEN).expect("golden");
    for case in golden["newFiles"].as_array().expect("new files") {
        let config = config(case);
        let dir = case["group"].as_str().expect("group");
        let group = FileGroup {
            path: dir.to_string(),
            files: case["files"]
                .as_array()
                .expect("files")
                .iter()
                .map(|name| FileEntry {
                    name: name.as_str().expect("name").to_string(),
                    path: format!("{dir}/{}", name.as_str().expect("name")),
                    ..FileEntry::default()
                })
                .collect(),
            ..FileGroup::default()
        };
        let values: Map<String, Value> =
            serde_json::from_value(case["values"].clone()).expect("values");
        let format = FrontmatterFormat::Yaml;
        let built = match match_collection_for_dir(&config, "/site", dir) {
            Some(entry) => new_entry_file(entry, &group, &values, format),
            None => build_new_file("/site", &group, &config, format),
        };
        assert_eq!(
            built.path,
            case["result"]["path"].as_str().expect("path"),
            "{case}"
        );
        assert_eq!(
            built.content,
            case["result"]["content"].as_str().expect("content"),
            "{case}"
        );
        let title =
            serde_json::to_string(values.get("title").unwrap_or(&Value::String(String::new())))
                .expect("title");
        let renamed = rename_target_for_content(
            "/site",
            "/site/src/content/posts/old.md",
            &format!("---\ntitle: {title}\n---\n"),
            &config,
        );
        assert_eq!(renamed.as_deref(), case["rename"].as_str(), "{case}");
    }
}
