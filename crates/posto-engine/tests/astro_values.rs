//! Fills in a file through the form for the site in posto-core's
//! `fixtures/astro-versions`, one value for each kind of field. Astro 5, 6 and
//! 7 all build a site with the result, `written.md` there.

use posto_core::project::astro::collections::build_astro_config;
use posto_core::project::astro::config_source::load_content_config;
use posto_core::project::detect::ProjectType;
use posto_core::project::schemas::json_schema::schema_fields;
use posto_core::{
    Collection, DataFile, DataFormat, DirFile, PathKind, PathSegment, ProjectIo, SiteConfig,
};
use posto_engine::file_groups::data_group;
use posto_engine::form::{Control, FieldAction, FieldRow, Form, FormContext};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

const VERSIONS: [&str; 3] = ["5", "6", "7"];
const FILE: &str = "/site/src/things/a.md";

fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../posto-core/tests/fixtures/astro-versions")
        .join(path)
}

/// A site with only a content config.
struct Config(String);

impl ProjectIo for Config {
    fn path_exists(&self, path: &str, _: Option<PathKind>) -> Result<bool, String> {
        Ok(path == "/site/src/content.config.ts")
    }

    fn read_text_file_optional(&self, path: &str) -> Result<Option<String>, String> {
        Ok((path == "/site/src/content.config.ts").then(|| self.0.clone()))
    }

    fn list_dir_files_optional(&self, _: &str, _: &[&str]) -> Result<Option<Vec<DirFile>>, String> {
        Ok(None)
    }
}

fn things(version: &str) -> Collection {
    let read = |path: &str| std::fs::read_to_string(fixture(path)).unwrap();
    let config = load_content_config("/site", &Config(read("content.config.ts"))).unwrap();
    let source = read(&format!("{version}/things.schema.json"));
    let schemas = [("things".to_string(), schema_fields(&source, false))].into();
    let content = build_astro_config(&schemas, &config).content;
    content
        .into_iter()
        .find(|entry| entry.name == "things")
        .unwrap()
}

fn form(version: &str, content: &str) -> Form {
    Form::frontmatter(FILE, content, Some(things(version)))
}

fn path(text: &str) -> Vec<PathSegment> {
    text.split('.')
        .map(|part| match part.parse::<usize>() {
            Ok(index) => index.into(),
            Err(_) => part.into(),
        })
        .collect()
}

fn rows(form: &Form) -> Vec<FieldRow> {
    form.rows(&FormContext {
        config: &SiteConfig::default(),
        root: "/site",
        groups: &[],
        project: &ProjectType::Generic.into(),
        developer_mode: false,
        choices: None,
    })
}

fn control(form: &Form, name: &str) -> Control {
    let mut rows = rows(form).into_iter();
    rows.find(|row| row.name == name).unwrap().control
}

#[test]
fn a_value_for_every_kind_of_field() {
    for version in VERSIONS {
        let mut form = form(version, "---\ntitle: T\n---\nBody\n");
        let mut last = String::new();
        let mut apply = |edit: &dyn Fn(&mut Form) -> Option<posto_engine::form::FormChange>| {
            last = edit(&mut form).expect("the edit applies").content;
        };
        for (at, text) in [
            ("seo.title", "S"),
            ("flagged", "ABC"),
            ("site", "https://example.com"),
            ("mail", "ada@example.com"),
            ("maybeText", "x"),
            ("maybeText", ""),
            ("nullish", "x"),
            ("nullish", ""),
            ("mixed", "5"),
            ("both.a", "a"),
            ("person.name", "Ada"),
            ("nav.label", "Home"),
        ] {
            apply(&|form| form.set_text(&path(at), text));
        }
        for (at, number) in [
            ("positive", 0.5),
            ("below", 5.9),
            ("whole", 3.0),
            ("both.b", 2.0),
        ] {
            apply(&|form| form.set_number(&path(at), Some(number)));
        }
        for (at, date) in [
            ("day", "2026-08-06"),
            ("textDay", "2026-08-06"),
            ("textTime", "2026-08-06T10:30"),
            ("offsetTime", "2026-08-06T10:30"),
            ("localTime", "2026-08-06T10:30"),
        ] {
            apply(&|form| form.set_date(&path(at), date));
        }
        for (at, choice) in [
            ("size", "m"),
            ("columns", "2"),
            ("width", "true"),
            ("first", "a"),
            ("author", "ada"),
            ("meta.author", "core"),
            ("link.type", "entry"),
            ("link.to", "ada"),
        ] {
            apply(&|form| form.set_choice(&path(at), Some(choice)));
        }
        apply(&|form| form.set_text(&path("link.label"), "Ada"));
        apply(&|form| form.set_bool(&path("draft"), false));
        apply(&|form| form.list_append_value(&path("picks"), json!("b")));
        // The default list is what's being added to.
        apply(&|form| form.list_append_value(&path("tags"), json!("y")));
        apply(&|form| form.list_append(&path("blocks")));
        apply(&|form| form.set_choice(&path("blocks.0.kind"), Some("count")));
        apply(&|form| form.set_number(&path("blocks.0.value"), Some(7.0)));
        assert_eq!(form.errors().iter().collect::<Vec<_>>(), [], "{version}");

        let expected = fixture("written.md");
        if std::env::var_os("POSTO_RECORD").is_some() {
            std::fs::write(&expected, &last).unwrap();
        }
        assert_eq!(
            last,
            std::fs::read_to_string(expected).unwrap(),
            "Astro {version}"
        );
    }
}

#[test]
fn structured_values_without_a_control_are_shown_and_kept() {
    let source = "---\ntitle: T\nseo: {title: S}\nscores: {a: 1, b: 2} # kept\npoint: [1, 2]\nmatrix:\n  - [1, 2]\n---\n";
    for version in VERSIONS {
        let mut form = form(version, source);
        assert!(form.is_valid());
        assert_eq!(
            control(&form, "scores"),
            Control::Unsupported {
                value: "a: 1\nb: 2".into()
            }
        );
        assert_eq!(
            control(&form, "toggle"),
            Control::Unsupported {
                value: String::new()
            }
        );
        assert_eq!(form.set_text(&path("scores"), "typed"), None);
        let change = form.set_text(&path("title"), "New").unwrap();
        assert!(form.is_valid());
        for line in ["scores: {a: 1, b: 2} # kept", "point: [1, 2]", "  - [1, 2]"] {
            assert!(change.content.contains(line), "{}", change.content);
        }
    }
}

#[test]
fn a_union_shows_the_fields_of_the_chosen_branch() {
    let source = "---\ntitle: T\nseo: {title: S}\nlink: {type: url, href: https://example.com, label: L}\n---\n";
    let mut form = form("7", source);
    let names = |form: &Form| -> Vec<String> {
        match control(form, "link") {
            Control::Object { children } => children.into_iter().map(|row| row.name).collect(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(names(&form), ["type", "href", "label"]);
    let change = form.set_choice(&path("link.type"), Some("entry")).unwrap();
    assert!(!form.is_valid(), "the new branch needs its own field");
    assert_eq!(names(&form), ["type", "label", "to"]);
    // The other branch's value stays until the user removes it.
    assert!(change.content.contains("href: https://example.com"));
}

#[test]
fn defaults_are_shown_but_not_written() {
    let mut form = form("7", "---\ntitle: T\nseo: {title: S}\nmaybeText: x\n---\n");
    assert_eq!(control(&form, "draft"), Control::Boolean { checked: true });
    match control(&form, "status") {
        Control::Select { value, .. } => assert_eq!(value.as_deref(), Some("old")),
        other => panic!("{other:?}"),
    }
    match control(&form, "tags") {
        Control::List(list) => assert_eq!(list.items.len(), 1),
        other => panic!("{other:?}"),
    }
    let change = form.set_text(&path("title"), "New").unwrap();
    // Keys Astro requires, but lets be null, are the exception.
    assert_eq!(
        change.content,
        "---\ntitle: \"New\"\nseo: {title: S}\nmaybeText: x\nmaybeCount: null\nmaybeDay: null\nmaybeTag: null\n---\n"
    );
    let change = form.list_remove(&path("tags"), 0).unwrap();
    assert!(change.content.contains("tags: []"), "{}", change.content);
}

#[test]
fn new_entries_have_what_the_schema_requires_to_be_there() {
    let values = posto_core::schema::filename::new_entry_values("{primary}.md", &things("7"));
    assert_eq!(
        Value::Object(values),
        json!({"title": "Untitled", "maybeText": null, "maybeCount": null, "maybeDay": null, "maybeTag": null, "seo": {"title": ""}})
    );
}

#[test]
fn an_empty_value_follows_what_the_format_can_say() {
    let clear = |source: &str| {
        let mut form = form("7", source);
        let change = form.set_number(&path("maybeCount"), None).unwrap();
        (
            change.content,
            form.is_valid(),
            form.errors().get("maybeCount").map(str::to_string),
        )
    };
    let fields = |rest: &str| {
        format!(
            "title: T\nseo: {{title: S}}\nmaybeText: x\n{rest}maybeDay: 2026-08-06\nmaybeTag: a\n"
        )
    };
    let (yaml, valid, _) = clear(&format!("---\n{}---\n", fields("maybeCount: 1\n")));
    assert_eq!(
        (yaml, valid),
        (format!("---\n{}---\n", fields("maybeCount: null\n")), true)
    );
    let json = r#"{"title": "T", "seo": {"title": "S"}, "maybeText": "x", "maybeCount": 1, "maybeDay": "2026-08-06", "maybeTag": "a"}"#;
    let (content, valid, _) = clear(&format!("{json}\n\nBody\n"));
    assert!(valid);
    assert!(content.contains(r#""maybeCount": null"#), "{content}");
    // TOML has no null, and Astro rejects a file without the key.
    let toml = "+++\ntitle = \"T\"\nmaybeText = \"x\"\nmaybeCount = 1\nmaybeDay = 2026-08-06\nmaybeTag = \"a\"\nseo = { title = \"S\" }\n+++\n";
    let (content, valid, error) = clear(toml);
    assert_eq!(content, toml);
    assert!(!valid);
    assert_eq!(error.as_deref(), Some("maybeCount is required"));
}

#[test]
fn unions_and_build_defaults_work_in_every_format() {
    for source in [
        "---\ntitle: T\nseo: {title: S}\nmaybeText: x\nmaybeCount: 1\nmaybeDay: 2026-08-06\nmaybeTag: a\nblocks: [{kind: count, value: 1}]\n---\n",
        "{\"title\": \"T\", \"seo\": {\"title\": \"S\"}, \"maybeText\": \"x\", \"maybeCount\": 1, \"maybeDay\": \"2026-08-06\", \"maybeTag\": \"a\", \"blocks\": [{\"kind\": \"count\", \"value\": 1}]}\n",
        "+++\ntitle = \"T\"\nmaybeText = \"x\"\nmaybeCount = 1\nmaybeDay = 2026-08-06\nmaybeTag = \"a\"\nseo = { title = \"S\" }\nblocks = [{ kind = \"count\", value = 1 }]\n+++\n",
    ] {
        let mut form = form("7", source);
        assert_eq!(control(&form, "draft"), Control::Boolean { checked: true });
        let field = form.field(&path("blocks.0.value")).unwrap();
        assert_eq!(field.kind, "number");
        form.list_append_value(&path("tags"), json!("y")).unwrap();
        assert!(form.is_valid());
        assert_eq!(form.value(&path("tags")), Some(json!(["x", "y"])));
        form.set_choice(&path("blocks.0.kind"), Some("text"));
        assert_eq!(form.field(&path("blocks.0.value")).unwrap().kind, "string");
        let change = form.set_text(&path("blocks.0.value"), "v").unwrap();
        assert!(form.is_valid(), "{}", change.content);
        // Reading it back gives the same.
        let reread = self::form("7", &change.content);
        assert_eq!(reread.values(), form.values());
        assert!(reread.value(&path("draft")).is_none(), "{}", change.content);
    }
}

#[test]
fn entries_are_created_only_where_the_collection_takes_them() {
    let fields = ["pages", "people", "far", "list"].map(
        |name| json!({ "name": name, "type": "reference", "options": { "collection": name } }),
    );
    let entry: Collection = serde_json::from_value(
        json!({ "name": "posts", "type": "collection", "path": "posts", "fields": fields }),
    )
    .unwrap();
    let config: SiteConfig = serde_json::from_value(json!({
        "media": [],
        "content": [
            { "name": "pages", "type": "collection", "path": "", "include": ["*.md"], "fields": [] },
            { "name": "people", "type": "collection", "path": "people", "include": ["*.{yml,yaml}"], "fields": [] },
            { "name": "far", "type": "collection", "path": "", "unresolved": true, "fields": [] },
            { "name": "list", "type": "collection", "path": "list.json", "dataFile": { "format": "json", "path": "list.json" }, "fields": [] },
        ],
    }))
    .unwrap();
    let form = Form::frontmatter("/site/posts/a.md", "---\n---\n", Some(entry));
    let rows = form.rows(&FormContext {
        config: &config,
        root: "/site",
        groups: &[],
        project: &ProjectType::Generic.into(),
        developer_mode: false,
        choices: None,
    });
    let offered: Vec<bool> = rows
        .iter()
        .flat_map(|row| &row.actions)
        .map(|action| {
            matches!(
                action,
                FieldAction::CreateReference {
                    collection: Some(_),
                    ..
                }
            )
        })
        .collect();
    assert_eq!(offered, [true, true, false, true]);
}

/// The first entry of a data file whose schema has nullable keys.
fn data_form(format: DataFormat, content: &str) -> Form {
    let schema = json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "note": { "type": ["string", "null"] },
            "seo": {
                "type": "object",
                "properties": { "title": { "type": ["string", "null"] } },
                "required": ["title"],
            },
        },
        "required": ["name", "note"],
    });
    let collection = Collection {
        name: "people".into(),
        fields: schema_fields(&schema.to_string(), true).unwrap(),
        data_file: Some(DataFile {
            path: "people".into(),
            format,
            positional: None,
        }),
        ..Collection::default()
    };
    let group = data_group("/site", &collection, content).unwrap();
    let entry = group.files[0].data_entry.clone().unwrap();
    Form::data("/site/people", content, collection, entry)
}

#[test]
fn an_empty_required_key_of_a_data_file_is_null_where_the_format_has_it() {
    let mut json_form = data_form(DataFormat::Json, r#"{ "ada": { "name": "Ada" } }"#);
    let change = json_form.set_text(&path("name"), "Ada L").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&change.content).unwrap(),
        // Nothing makes up the optional `seo`.
        json!({"ada": {"name": "Ada L", "note": null}})
    );
    let mut toml = data_form(DataFormat::Toml, "[ada]\nname = \"Ada\"\nnote = \"n\"\n");
    let change = toml.set_text(&path("note"), "").unwrap();
    // Text can be empty there instead.
    assert_eq!(change.content, "[ada]\nname = \"Ada\"\nnote = \"\"\n");
    assert!(toml.is_valid());
}
