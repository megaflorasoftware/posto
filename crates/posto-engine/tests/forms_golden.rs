//! Replays edits through `Form` and `new_file`, and checks every write byte for
//! byte. `POSTO_RECORD=1` records what the form writes now; the cases came from
//! the TypeScript editors, which are gone.

use posto_core::frontmatter::FrontmatterFormat;
use posto_core::schema::matching::match_collection_for_dir;
use posto_core::{Collection, FileEntry, FileGroup, PathSegment, SiteConfig};
use posto_engine::file_groups::data_group;
use posto_engine::form::{Form, FormChange};
use posto_engine::new_file::{
    build_new_file, new_entry_file, rename_target_for_content, NewFileSite,
};
use serde_json::{json, Map, Value};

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
fn form_edits_write_what_was_recorded() {
    let golden: Value = serde_json::from_str(GOLDEN).expect("golden");
    let cases = golden["forms"].as_array().expect("forms");
    assert!(cases.len() >= 10);
    let record = std::env::var_os("POSTO_RECORD").is_some();
    let mut recorded = golden["forms"].clone();
    for (index, case) in cases.iter().enumerate() {
        let name = case["name"].as_str().expect("name");
        let file_path = case["path"].as_str().expect("path");
        let content = case["content"].as_str().expect("content");
        let entry = entry(case);
        let mut form = match case.get("entryId") {
            Some(id) => {
                let entry = entry.expect("data collection");
                let group = data_group("/site", &entry, content).expect("group");
                let mut files = group.files.into_iter();
                let file = files.find(|file| *id == json!(file.name));
                let data_entry = file.and_then(|file| file.data_entry).expect("entry");
                assert_eq!(data_entry.path, path(&case["entryPath"]));
                Form::data(file_path, content, entry, data_entry)
            }
            None => Form::frontmatter(file_path, content, entry),
        };
        let ops = case["ops"].as_array().expect("ops");
        let results = case["results"].as_array().expect("results");
        assert_eq!(ops.len(), results.len());
        for (step, (op, expected)) in ops.iter().zip(results).enumerate() {
            let change = apply(&mut form, op);
            let result = change.as_ref().map_or(
                Value::Null,
                |change| json!({"content": change.content, "valid": form.is_valid()}),
            );
            if record {
                recorded[index]["results"][step] = result;
            } else {
                assert_eq!(result, *expected, "{name}, step {step}: {op}");
            }
            if let Some(change) = &change {
                // The app feeds every write back, as the TypeScript does.
                form.sync(&change.content);
            }
        }
    }
    if record {
        let mut golden = golden.clone();
        golden["forms"] = recorded;
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden/forms.json");
        let text = serde_json::to_string_pretty(&golden).expect("json");
        std::fs::write(path, text + "\n").expect("golden written");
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
        let site = NewFileSite {
            root: "/site",
            config: &config,
            project: &posto_core::project::detect::ProjectType::Astro.into(),
            io: &posto_backend::NativeIo,
        };
        let built = match match_collection_for_dir(&config, "/site", dir) {
            Some(entry) => new_entry_file(site, entry, &group, &values, format),
            None => build_new_file(site, &group, format).expect("built"),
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
