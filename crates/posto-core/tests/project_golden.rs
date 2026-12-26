//! Compares the `.posto` ports with output recorded from the TypeScript, which
//! is gone, and a synthetic Astro site's config with the
//! last one recorded here.

mod project_support;

use posto_core::posto::config::{
    merge_posto_config, parse_posto_collection, parse_posto_index, update_posto_collection_source,
    update_posto_field_template_source, update_posto_index_source, PostoCollectionSettings,
    PostoConfig, PostoFile, PostoIndex, POSTO_CONFIG_VERSION,
};
use posto_core::project::astro::{load_astro_derived_config, ASTRO_ADAPTER};
use posto_core::project::content_source::ContentSource as _;
use posto_core::project::media_library::serialize_image_library_metadata;
use posto_core::{
    CollectionSort, DirFile, FieldTemplateSchema, MetadataExtension, PathKind, ProjectIo,
};
use project_support::DiskIo;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/project.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// A site directory seen at the virtual root `/site`, as the generator sees it.
struct SiteIo {
    dir: PathBuf,
}

impl SiteIo {
    fn real(&self, path: &str) -> String {
        let relative = path
            .strip_prefix("/site")
            .unwrap_or(path)
            .trim_start_matches('/');
        self.dir.join(relative).to_string_lossy().into_owned()
    }
}

impl ProjectIo for SiteIo {
    fn path_exists(&self, path: &str, kind: Option<PathKind>) -> Result<bool, String> {
        DiskIo.path_exists(&self.real(path), kind)
    }

    fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
        DiskIo.read_text_file_optional(&self.real(path))
    }

    fn list_dir_files_optional(
        &self,
        dir: &str,
        extensions: &[&str],
    ) -> Result<Option<Vec<DirFile>>, String> {
        let listed = DiskIo.list_dir_files_optional(&self.real(dir), extensions)?;
        Ok(listed.map(|files| {
            files
                .into_iter()
                .map(|file| DirFile {
                    path: format!("{dir}/{}", file.name),
                    name: file.name,
                })
                .collect()
        }))
    }
}

fn posto_config(io: &SiteIo) -> PostoConfig {
    let index = io
        .read_text_file_optional("/site/.posto/index.json")
        .unwrap();
    let PostoIndex {
        collection_order,
        project,
        dev_command: _,
        media_sources,
        ..
    } = index.as_deref().map(parse_posto_index).unwrap_or_default();
    let mut config = PostoConfig {
        project,
        collection_order,
        media_sources,
        ..PostoConfig::default()
    };
    let files = io
        .list_dir_files_optional("/site/.posto/collections", &["json"])
        .unwrap()
        .unwrap_or_default();
    for file in files {
        let source = io.read_text_file_optional(&file.path).unwrap().unwrap();
        if let Some(settings) = parse_posto_collection(&source) {
            config
                .collections
                .insert(file.name.trim_end_matches(".json").to_string(), settings);
        }
    }
    config
}

/// Numbers as floats, so `1` from JavaScript equals Rust's `1.0`.
fn numbers_as_floats(value: Value) -> Value {
    match value {
        Value::Number(number) => json!(number.as_f64().unwrap()),
        Value::Array(items) => Value::Array(items.into_iter().map(numbers_as_floats).collect()),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| (key, numbers_as_floats(item)))
                .collect(),
        ),
        other => other,
    }
}

/// Compares as JSON values (key order aside, which these models don't write
/// to disk), pointing at the first difference.
fn assert_same(actual: Value, expected: Value, context: &str) {
    let (actual, expected) = (numbers_as_floats(actual), numbers_as_floats(expected));
    if actual != expected {
        let actual_text = serde_json::to_string_pretty(&actual).unwrap();
        let expected_text = serde_json::to_string_pretty(&expected).unwrap();
        let line = actual_text
            .lines()
            .zip(expected_text.lines())
            .position(|(a, b)| a != b)
            .unwrap_or(0);
        let window = |text: &str| {
            text.lines()
                .skip(line.saturating_sub(8))
                .take(16)
                .collect::<Vec<_>>()
                .join("\n")
        };
        panic!(
            "{context} differs near line {line}\n--- actual\n{}\n--- recorded\n{}",
            window(&actual_text),
            window(&expected_text)
        );
    }
}

fn site_io() -> SiteIo {
    SiteIo {
        dir: Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/astro-site"),
    }
}

/// The fixture site's config, before and after `.posto` settings. Run with
/// `POSTO_RECORD=1` to accept a change, and read the diff.
#[test]
fn astro_site_matches_the_recorded_config() {
    let io = site_io();
    let mut derived = load_astro_derived_config("/site", &io).unwrap().unwrap();
    let mut merged = merge_posto_config(&derived.config, Some(&posto_config(&io)));
    for config in [&mut derived.config, &mut merged] {
        ASTRO_ADAPTER.settle("/site", config, &io);
    }
    let actual = json!({ "derived": derived, "merged": merged });
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/astro-site.json");
    if std::env::var_os("POSTO_RECORD").is_some() {
        let text = serde_json::to_string_pretty(&actual).unwrap();
        std::fs::write(&path, text + "\n").unwrap();
    }
    let recorded = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_same(actual, recorded, "site config");
}

#[test]
fn site_settings_rewrites_match_typescript() {
    let io = site_io();
    let golden = golden();
    let recorded = &golden["site"];
    let rewrites = recorded["rewrites"].as_array().unwrap();
    assert!(!rewrites.is_empty());
    for rewrite in rewrites {
        let name = rewrite["path"].as_str().unwrap();
        let path = match name {
            "index.json" => "/site/.posto/index.json".to_string(),
            name => format!("/site/.posto/collections/{name}"),
        };
        let source = io.read_text_file_optional(&path).unwrap().unwrap();
        let output = if name == "index.json" {
            let order = parse_posto_index(&source)
                .collection_order
                .unwrap_or_default();
            update_posto_index_source(&PostoFile::index(Some(&source)), &order)
        } else {
            let settings = parse_posto_collection(&source).unwrap_or_default();
            let file = PostoFile::collection("posts", Some(&source), None);
            match rewrite["field"].as_str() {
                Some(field) => {
                    let fields = settings.fields.unwrap_or_default();
                    let schema = fields
                        .iter()
                        .find(|(name, _)| name == field)
                        .and_then(|(_, schema)| schema.as_ref());
                    update_posto_field_template_source(&file, &[field], schema)
                }
                None => update_posto_collection_source(&file, &settings),
            }
        };
        if !can_be_given_back(&source) {
            assert!(output.is_err(), "{rewrite}");
            continue;
        }
        let recorded = rewrite["output"].as_str().unwrap();
        let expected = match name {
            "index.json" => with_version(recorded),
            _ => recorded.to_string(),
        };
        assert_eq!(output, Ok(expected), "{rewrite}");
    }
}

fn string(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

fn template(value: &Value) -> FieldTemplateSchema {
    serde_json::from_value(value.clone()).unwrap()
}

fn settings(value: &Value) -> PostoCollectionSettings {
    PostoCollectionSettings {
        display_name: string(&value["displayName"]),
        entry_name: string(&value["entryName"]),
        filename: string(&value["filename"]),
        sort: (!value["sort"].is_null())
            .then(|| serde_json::from_value::<CollectionSort>(value["sort"].clone()).unwrap()),
        pinned: value["pinned"]
            .as_array()
            .map(|items| items.iter().filter_map(string).collect()),
        fields: value["fields"].as_object().map(|fields| {
            fields
                .iter()
                .map(|(name, schema)| (name.clone(), (!schema.is_null()).then(|| template(schema))))
                .collect()
        }),
        ..PostoCollectionSettings::default()
    }
}

/// The TypeScript kept a version of 0, which is 1 now, and gave it to new files.
fn with_version(recorded: &str) -> String {
    let written = recorded.replacen("\"version\": 0", "\"version\": 1", 1);
    assert_ne!(written, recorded);
    written
}

/// The TypeScript started afresh when it couldn't read a file, wrote over ones of
/// a newer version, rounded long numbers and kept one of two equal keys.
fn can_be_given_back(source: &str) -> bool {
    let doc: Value = match source {
        "" => return true,
        r#"{"a":1,"a":2}"# => return false,
        source if source.contains("12345678901234567890") => return false,
        source => serde_json::from_str(source).unwrap_or_default(),
    };
    let known = match &doc["version"] {
        Value::Null => true,
        version => version
            .as_f64()
            .is_some_and(|version| version <= f64::from(POSTO_CONFIG_VERSION)),
    };
    doc.is_object() && known
}

#[test]
fn posto_writers_match_typescript_byte_for_byte() {
    let golden = golden();
    let cases = golden["writers"].as_array().unwrap();
    assert!(cases.len() > 100);
    for case in cases {
        let source = case["source"].as_str();
        let file = match case["writer"] == "index" {
            true => PostoFile::index(source),
            false => PostoFile::collection("posts", source, None),
        };
        let output = match case["writer"].as_str().unwrap() {
            "collection" => update_posto_collection_source(&file, &settings(&case["settings"])),
            "fieldTemplate" => {
                let schema = (!case["schema"].is_null()).then(|| template(&case["schema"]));
                update_posto_field_template_source(
                    &file,
                    &[case["field"].as_str().unwrap()],
                    schema.as_ref(),
                )
            }
            "index" => {
                let order: Vec<String> = case["order"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(string)
                    .collect();
                update_posto_index_source(&file, &order)
            }
            writer => panic!("unknown writer {writer}"),
        };
        // An order has no place in a list.
        let list = source.is_some_and(|source| source.contains("\"collections\":["));
        let whole = source.is_none_or(can_be_given_back) && !(list && case["writer"] == "index");
        assert_eq!(output.is_ok(), whole, "{case}: {output:?}");
        if whole {
            let recorded = case["output"].as_str().unwrap();
            let expected = match case["writer"] == "index" {
                true => with_version(recorded),
                false => recorded.to_string(),
            };
            assert_eq!(output, Ok(expected), "{case}");
        }
    }
}

fn index_json(index: PostoIndex) -> Value {
    let mut map = Map::new();
    if let Some(order) = index.collection_order {
        map.insert("collectionOrder".into(), json!(order));
    }
    if let Some(project) = index.project {
        map.insert("project".into(), json!(project));
    }
    if let Some(sources) = index.media_sources {
        map.insert(
            "mediaSources".into(),
            serde_json::to_value(sources).unwrap(),
        );
    }
    Value::Object(map)
}

fn collection_json(settings: Option<PostoCollectionSettings>) -> Value {
    let only_newer = PostoCollectionSettings {
        newer: true,
        ..PostoCollectionSettings::default()
    };
    let Some(settings) = settings.filter(|settings| *settings != only_newer) else {
        return Value::Null;
    };
    let mut map = Map::new();
    let mut put = |key: &str, value: Option<Value>| {
        if let Some(value) = value {
            map.insert(key.into(), value);
        }
    };
    put("displayName", settings.display_name.map(Value::String));
    put("entryName", settings.entry_name.map(Value::String));
    put("filename", settings.filename.map(Value::String));
    put(
        "sort",
        settings
            .sort
            .map(|sort| serde_json::to_value(sort).unwrap()),
    );
    put("pinned", settings.pinned.map(|pinned| json!(pinned)));
    put(
        "fields",
        settings.fields.map(|fields| {
            Value::Object(
                fields
                    .into_iter()
                    .map(|(name, schema)| (name, serde_json::to_value(schema).unwrap()))
                    .collect(),
            )
        }),
    );
    Value::Object(map)
}

#[test]
fn posto_readers_match_typescript() {
    for case in golden()["readers"].as_array().unwrap() {
        let source = case["source"].as_str().unwrap();
        assert_same(
            index_json(parse_posto_index(source)),
            case["index"].clone(),
            source,
        );
        assert_same(
            collection_json(parse_posto_collection(source)),
            case["collection"].clone(),
            source,
        );
    }
}

#[test]
fn image_metadata_serializes_like_typescript() {
    for case in golden()["metadata"].as_array().unwrap() {
        let format = match case["format"].as_str().unwrap() {
            "json" => MetadataExtension::Json,
            _ => MetadataExtension::Yaml,
        };
        let value = case["value"].as_object().unwrap();
        assert_eq!(
            serialize_image_library_metadata(value, format),
            case["output"].as_str().unwrap(),
            "{case}"
        );
    }
}
