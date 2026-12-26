//! Schemas as Astro 5, 6 and 7 generate them for the same content config, in
//! `fixtures/astro-versions`, and shapes that config doesn't have.

mod project_support;

use posto_core::project::astro::collections::build_astro_config;
use posto_core::project::schemas::content_config::Location;
use posto_core::project::schemas::json_schema::schema_fields;
use posto_core::schema::validate::validate_form;
use posto_core::{Collection, Field, Pattern, SiteConfig};
use project_support::content_config;
use serde_json::{json, Value};
use std::path::Path;

const VERSIONS: [&str; 3] = ["5", "6", "7"];

fn site(version: &str) -> SiteConfig {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/astro-versions");
    let read = |path: &str| std::fs::read_to_string(dir.join(path)).unwrap();
    let config = content_config(&read("content.config.ts"));
    let schemas = ["joined", "pages", "people", "teams", "things"]
        .map(|name| {
            let items = matches!(config.collections[name].location, Location::File { .. });
            let source = read(&format!("{version}/{name}.schema.json"));
            (name.to_string(), schema_fields(&source, items))
        })
        .into();
    build_astro_config(&schemas, &config)
}

fn collection<'a>(config: &'a SiteConfig, name: &str) -> &'a Collection {
    let mut content = config.content.iter();
    content.find(|entry| entry.name == name).unwrap()
}

fn find<'a>(fields: &'a [Field], path: &str) -> &'a Field {
    let (name, rest) = path.split_once('.').unwrap_or((path, ""));
    let field = fields.iter().find(|field| field.name == name);
    let field = field.unwrap_or_else(|| panic!("no field {path}"));
    match rest {
        "" => field,
        rest => find(field.fields.as_deref().unwrap(), rest),
    }
}

fn kinds(fields: &[Field]) -> Vec<(&str, &str)> {
    fields
        .iter()
        .map(|field| (field.name.as_str(), field.kind.as_str()))
        .collect()
}

fn errors(fields: &[Field], values: Value) -> Vec<String> {
    validate_form(fields, values.as_object().unwrap())
        .into_iter()
        .map(|(key, message)| format!("{key}: {message}"))
        .collect()
}

#[test]
fn entries_of_a_data_file_keep_their_fields() {
    for version in VERSIONS {
        let config = site(version);
        let people = collection(&config, "people");
        assert!(people.data_file.is_some());
        assert_eq!(
            kinds(&people.fields),
            [
                ("name", "string"),
                ("team", "reference"),
                ("links", "object")
            ],
            "Astro {version}"
        );
    }
    // Before 5.14, the schema was one entry's.
    let old = r#"{"type":"object","properties":{"name":{"type":"string"}}}"#;
    assert_eq!(
        kinds(&schema_fields(old, true).unwrap()),
        [("name", "string")]
    );
}

#[test]
fn every_kind_of_value_has_a_control_or_is_unsupported() {
    for version in VERSIONS {
        let config = site(version);
        let things = &collection(&config, "things").fields;
        for (kind, names) in [
            (
                "string",
                "title flagged site mail maybeText nullish mixed both.a nav.label",
            ),
            ("image", "cover"),
            (
                "date",
                "day stamp textDay textTime offsetTime localTime maybeDay",
            ),
            (
                "number",
                "positive below whole maybeCount both.b person.age",
            ),
            ("boolean", "draft seo.noindex og.noindex"),
            (
                "select",
                "maybeTag size columns width status first picks link.type blocks.kind",
            ),
            ("reference", "author meta.author link.to"),
            ("object", "seo og meta both link blocks person nav"),
            ("unsupported", "scores point matrix toggle extra"),
        ] {
            for name in names.split(' ') {
                assert_eq!(find(things, name).kind, kind, "Astro {version}: {name}");
            }
        }
    }
}

#[test]
fn references_are_told_apart_by_path() {
    for version in VERSIONS {
        let config = site(version);
        let things = &collection(&config, "things").fields;
        let target = |path| find(things, path).options.collection.as_deref();
        assert_eq!(target("author"), Some("people"));
        assert_eq!(target("meta.author"), Some("teams"));
        assert_eq!(target("link.to"), Some("people"));
    }
}

#[test]
fn unions_and_intersections_describe_whole_entries() {
    for version in VERSIONS {
        let config = site(version);
        let pages = &collection(&config, "pages").fields;
        assert_eq!(
            kinds(pages),
            [("layout", "select"), ("title", "string"), ("url", "string")]
        );
        assert_eq!(
            errors(pages, json!({"layout": "article", "title": "A"})),
            [""; 0]
        );
        assert_eq!(
            errors(pages, json!({"layout": "link", "title": "A"})),
            ["url: url is required"]
        );
        assert_eq!(
            kinds(&collection(&config, "joined").fields),
            [("title", "string"), ("order", "number")]
        );
    }
}

#[test]
fn values_the_build_rejects_are_errors() {
    for version in VERSIONS {
        let config = site(version);
        let things = &collection(&config, "things").fields;
        let invalid = |name: &str, value: Value| {
            let values = json!({"title": "T", "seo": {"title": "S"}, name: value});
            errors(things, values)
        };
        for (name, value, message) in [
            ("flagged", json!("a1"), "Must match pattern /^[a-z]+$/i"),
            ("positive", json!(0), "Must be more than 0"),
            ("below", json!(6), "Must be less than 6"),
            ("whole", json!(1.5), "Must be a whole number"),
            (
                "site",
                json!("example.com"),
                "Must be a full URL, such as https://example.com",
            ),
            ("mail", json!("ada@"), "Must be an email address"),
            (
                "textDay",
                json!("Jul 8 2022"),
                "Must be a date like 2026-08-06",
            ),
            (
                "textTime",
                json!("2026-08-06"),
                "Must be a date and time like 2026-08-06T10:30:00Z",
            ),
        ] {
            assert_eq!(
                invalid(name, value),
                [format!("{name}: {message}")],
                "Astro {version}"
            );
        }
        for (name, value) in [
            ("flagged", json!("ABC")),
            ("positive", json!(0.1)),
            ("whole", json!(-3)),
            ("site", json!("mailto:ada@example.com")),
            ("site", json!("https://example.com/a?b#c")),
            ("maybeText", Value::Null),
            // Nothing in the form could fix these.
            ("scores", json!("not a record")),
            ("extra", Value::Null),
        ] {
            assert_eq!(invalid(name, value), [""; 0], "Astro {version}: {name}");
        }
    }
}

#[test]
fn defaults_are_the_builds_and_moments_are_dropped() {
    for version in VERSIONS {
        let config = site(version);
        let things = &collection(&config, "things").fields;
        let default = |path| find(things, path).options.build_default.clone();
        assert_eq!(default("draft"), Some(json!(true)));
        assert_eq!(default("status"), Some(json!("old")));
        assert_eq!(default("tags"), Some(json!(["x"])));
        assert_eq!(default("stamp"), None, "a frozen `new Date()`");
        assert!(things.iter().all(|field| field.default.is_none()));
    }
}

fn fields(properties: Value) -> Vec<Field> {
    let schema = json!({
        "type": "object",
        "properties": properties,
        "$defs": {
            "a/b": { "type": "string", "enum": ["x"] },
            "Loop": { "$ref": "#/$defs/Loop" },
            "Tree": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "left": { "$ref": "#/$defs/Tree" },
                },
            },
        },
    });
    schema_fields(&schema.to_string(), false).unwrap()
}

#[test]
fn a_required_value_nobody_can_edit_does_not_block_saving() {
    let schema = json!({ "type": "object", "properties": { "any": {} }, "required": ["any"] });
    let fields = schema_fields(&schema.to_string(), false).unwrap();
    // Astro 6 and 7 want the key, and take null.
    assert_eq!(fields[0].options.empty_as_null, Some(true));
    assert_eq!(errors(&fields, json!({})), [""; 0]);
}

#[test]
fn definitions_are_followed_until_they_repeat() {
    let fields = fields(json!({
        "escaped": { "$ref": "#/$defs/a~1b", "default": "x" },
        "loop": { "$ref": "#/$defs/Loop" },
        "missing": { "$ref": "#/$defs/Nope" },
        "remote": { "$ref": "https://example.com/schema.json" },
        "tree": { "$ref": "#/$defs/Tree" },
    }));
    assert_eq!(
        kinds(&fields),
        [
            ("escaped", "select"),
            ("loop", "unsupported"),
            ("missing", "unsupported"),
            ("remote", "unsupported"),
            ("tree", "object")
        ]
    );
    assert_eq!(fields[0].options.build_default, Some(json!("x")));
    assert_eq!(
        kinds(fields[4].fields.as_ref().unwrap()),
        [("name", "string"), ("left", "unsupported")]
    );
}

#[test]
fn intersections_combine_what_they_agree_on() {
    let fields = fields(json!({
        "both": { "type": "string", "allOf": [{ "pattern": "^a" }, { "pattern": "b$" }] },
        "range": { "allOf": [{ "type": "number", "minimum": 1 }, { "type": "integer", "minimum": 3, "maximum": 9 }] },
        "never": { "allOf": [{ "type": "string" }, { "type": "number" }] },
        "shared": {
            "allOf": [
                { "type": "object", "properties": { "id": { "type": "string" } }, "required": ["id"] },
                { "anyOf": [
                    { "type": "object", "properties": { "is": { "const": "a" }, "one": { "type": "string" } } },
                    { "type": "object", "properties": { "is": { "const": "b" }, "two": { "type": "string" } } },
                ] },
            ],
        },
    }));
    assert_eq!(errors(&fields, json!({"both": "a-b", "range": 4})), [""; 0]);
    assert_eq!(
        errors(&fields, json!({"both": "a-c", "range": 2})),
        [
            "both: Must match patterns ^a and b$",
            "range: Must be at least 3"
        ]
    );
    assert_eq!(fields[2].kind, "unsupported");
    let shared = fields[3].fields.as_ref().unwrap();
    assert_eq!(
        kinds(shared),
        [
            ("id", "string"),
            ("is", "select"),
            ("one", "string"),
            ("two", "string")
        ]
    );
    let conditions: Vec<bool> = shared.iter().map(|f| f.options.when.is_some()).collect();
    assert_eq!(conditions, [false, false, true, true]);
}

#[test]
fn an_undiscriminated_union_offers_each_field_it_can() {
    let object = |properties: Value, required: Value| json!({ "type": "object", "properties": properties, "required": required });
    let fields = fields(json!({
        "media": { "anyOf": [
            object(json!({ "alt": { "type": "string" }, "src": { "type": "string" }, "size": { "type": "number" } }), json!(["alt", "src"])),
            object(json!({ "alt": { "type": "string" }, "video": { "type": "string" }, "size": { "type": "string" } }), json!(["alt"])),
        ] },
    }));
    let media = fields[0].fields.as_ref().unwrap();
    assert_eq!(
        kinds(media),
        [
            ("alt", "string"),
            ("src", "string"),
            ("size", "unsupported"),
            ("video", "string")
        ]
    );
    let required: Vec<&str> = media
        .iter()
        .filter(|field| field.required == Some(true))
        .map(|field| field.name.as_str())
        .collect();
    assert_eq!(required, ["alt"]);
}

#[test]
fn schemas_that_are_not_one_entrys_fields_are_refused() {
    for schema in [
        json!({ "not": "a schema" }),
        json!({ "type": "string" }),
        json!({ "type": "object", "additionalProperties": { "type": "string" } }),
        json!({ "anyOf": [{ "type": "object", "properties": { "a": {} } }, { "type": "string" }] }),
    ] {
        assert_eq!(schema_fields(&schema.to_string(), false), None, "{schema}");
    }
    assert_eq!(schema_fields("{ unparseable", false), None);
    let empty = json!({ "type": "object", "properties": { "$schema": { "type": "string" } }, "additionalProperties": false });
    assert_eq!(schema_fields(&empty.to_string(), false), Some(vec![]));
}

#[test]
fn a_pattern_without_flags_stays_as_it_is() {
    let source = json!({ "type": "object", "properties": { "slug": { "type": "string", "pattern": "^[a-z]+$" } } });
    let fields = schema_fields(&source.to_string(), false).unwrap();
    assert_eq!(fields[0].pattern, Some(Pattern::Regex("^[a-z]+$".into())));
}

#[test]
fn what_nothing_fits_is_no_choice_of_a_union() {
    // Zod 3's `z.string().optional().nullable()` and the like.
    let never = json!({ "not": {} });
    let maybe =
        |schema: Value| json!({ "anyOf": [{ "anyOf": [never, schema] }, { "type": "null" }] });
    let fields = fields(json!({
        "text": maybe(json!({ "type": "string", "maxLength": 9 })),
        "tag": maybe(json!({ "type": "string", "enum": ["a", "b"] })),
        "group": maybe(json!({ "type": "object", "properties": { "a": { "type": "string" } } })),
        "tags": maybe(json!({ "type": "array", "items": { "anyOf": [never, { "type": "string" }] } })),
        // `z.string().optional().and(…)`
        "both": { "allOf": [{ "anyOf": [never, { "type": "string" }] }, { "type": "string" }] },
        "never": never,
    }));
    assert_eq!(
        kinds(&fields),
        [
            ("text", "string"),
            ("tag", "select"),
            ("group", "object"),
            ("tags", "string"),
            ("both", "string"),
            ("never", "unsupported"),
        ]
    );
    assert!(fields.iter().all(|field| field.required.is_none()));
    assert_eq!(fields[0].options.max_length, Some(9.into()));
    assert!(fields[3].is_list());
}

#[test]
fn unions_of_text_numbers_and_booleans_say_what_they_take() {
    let any = |schemas: Value| json!({ "anyOf": schemas });
    let (text, number) = (json!({ "type": "string" }), json!({ "type": "number" }));
    let flag = json!({ "type": "boolean" });
    let auto = json!({ "type": "string", "const": "auto" });
    let fields = fields(json!({
        "text": any(json!([text, number])),
        "all": { "type": ["string", "number", "boolean", "null"] },
        "size": any(json!([{ "type": "integer", "minimum": 1 }, flag])),
        "width": any(json!([number, auto, { "type": "string", "enum": ["a.b", "full"] }])),
        "mail": any(json!([{ "type": "string", "format": "email" }, number])),
        "words": any(json!([auto, flag])),
        // One number isn't any number.
        "one": any(json!([text, { "type": "number", "const": 1 }])),
        "odd": any(json!([number, { "type": "boolean", "const": true }])),
        "day": any(json!([number, { "type": "string", "format": "date" }])),
        "object": any(json!([text, { "type": "object", "properties": { "a": text } }])),
        "list": any(json!([text, { "type": "array", "items": text }])),
    }));
    let types = |name: &str| {
        let field = find(&fields, name);
        let types = serde_json::to_value(&field.options.types).unwrap();
        (field.kind.clone(), types)
    };
    let string = |types: Value| ("string".to_string(), types);
    assert_eq!(types("text"), string(json!(["string", "number"])));
    assert_eq!(types("all"), string(json!(["string", "number", "boolean"])));
    assert_eq!(types("size"), string(json!(["number", "boolean"])));
    assert_eq!(types("width"), string(json!(["string", "number"])));
    assert_eq!(types("mail"), string(json!(["string", "number"])));
    assert_eq!(types("words").0, "select");
    assert_eq!(types("one"), string(Value::Null));
    for name in ["odd", "day", "object", "list"] {
        assert_eq!(types(name).0, "unsupported", "{name}");
    }
    let wrong = |name: &str, value: Value| errors(&fields, json!({ name: value }));
    let size = "size: Must be a number or true or false";
    for (name, value, expected) in [
        ("size", json!("x"), Some(size)),
        ("size", json!(0), Some("size: Must be at least 1")),
        ("size", json!(1.5), Some("size: Must be a whole number")),
        ("size", json!(false), None),
        ("width", json!(1.5), None),
        ("width", json!("a.b"), None),
        (
            "width",
            json!("axb"),
            Some("width: Must be a number or auto or a.b or full"),
        ),
        (
            "width",
            json!(true),
            Some("width: Must be text or a number"),
        ),
        ("mail", json!(3), None),
        ("mail", json!("3"), Some("mail: Must be an email address")),
        ("text", json!(true), Some("text: Must be text or a number")),
        ("all", Value::Null, None),
    ] {
        let expected: Vec<&str> = expected.into_iter().collect();
        assert_eq!(wrong(name, value.clone()), expected, "{name}: {value}");
    }
}
