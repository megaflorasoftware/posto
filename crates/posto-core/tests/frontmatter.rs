//! Ports of `packages/core/test/frontmatter-scalars.test.ts` and the
//! frontmatter half of `astro-date-fields.test.ts`, plus whole-file checks
//! against npm `yaml` recorded by scripts/golden/yaml.mjs.

use posto_core::astro::collections::parse_collection_schema;
use posto_core::pagescms::config::plain_date_field;
use posto_core::pagescms::frontmatter::{parse_file, serialize_file, set_value, SetOptions};
use posto_core::pagescms::frontmatter_scalars::scalar_frontmatter;
use posto_core::yaml::YamlDoc;
use posto_core::PathSegment;
use serde_json::{json, Value};

const FIXTURE: &str = include_str!("../../../packages/core/test/fixtures/frontmatter-scalars.md");

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

#[test]
fn scalar_frontmatter_normalizes_the_shared_fixture() {
    let expected = pairs(&[
        ("title", "A: colon"),
        ("slug", "hello:world"),
        ("leading_zero", "01"),
        ("integer", "12"),
        ("decimal", "1.5"),
        ("hexadecimal", "31"),
        ("hexadecimal_uppercase", "0X1F"),
        ("octal", "15"),
        ("octal_uppercase", "0O17"),
        ("enabled", "true"),
        ("disabled", "false"),
        ("legacy_boolean", "yes"),
        ("plain_with_comment", "visible"),
    ]);
    assert_eq!(scalar_frontmatter(FIXTURE), Some(expected));
}

#[test]
fn scalar_frontmatter_is_none_for_absent_or_invalid_frontmatter() {
    assert_eq!(scalar_frontmatter("# body only"), None);
    assert_eq!(scalar_frontmatter("---\nbroken: [\n---\n"), None);
}

const ISO_DATE_PATTERN: &str = r"^(?:\d{4}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12]\d|3[01]))$";

fn date_frontmatter(schema: Value, value: &str) -> String {
    let field = parse_collection_schema("posts", &schema.to_string())
        .expect("schema parses")
        .remove(0);
    let mut doc = YamlDoc::empty_map();
    let options = SetOptions {
        date_field: plain_date_field(Some(&field)),
    };
    set_value(
        &mut doc,
        &[PathSegment::Key("publish_date".into())],
        &json!(value),
        options,
    );
    doc.to_yaml().trim().to_string()
}

fn object(properties: Value) -> Value {
    let required: Vec<String> = properties.as_object().unwrap().keys().cloned().collect();
    json!({ "type": "object", "properties": properties, "required": required })
}

#[test]
fn real_dates_are_written_plain() {
    let schema = object(json!({ "publish_date": { "type": "string", "format": "date-time" } }));
    assert_eq!(
        date_frontmatter(schema, "2026-08-06"),
        "publish_date: 2026-08-06"
    );
}

#[test]
fn string_dates_keep_their_quotes() {
    let schema = object(json!({
        "publish_date": { "type": "string", "format": "date", "pattern": ISO_DATE_PATTERN }
    }));
    assert_eq!(
        date_frontmatter(schema, "2026-08-06"),
        "publish_date: \"2026-08-06\""
    );
}

#[test]
fn iso_datetimes_keep_their_quotes() {
    let schema = object(json!({
        "publish_date": { "type": "string", "format": "date-time", "pattern": "^\\d{4}-" }
    }));
    assert_eq!(
        date_frontmatter(schema, "2026-08-06T10:30:00Z"),
        "publish_date: \"2026-08-06T10:30:00Z\""
    );
}

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/yaml.json")).expect("golden/yaml.json parses")
}

#[test]
fn files_match_the_typescript() {
    let golden = golden();
    for case in golden["files"].as_array().unwrap() {
        let content = case["content"].as_str().unwrap();
        let parsed = parse_file(content);
        assert_eq!(
            parsed.had_frontmatter,
            case["had_frontmatter"].as_bool().unwrap(),
            "{content:?}"
        );
        assert_eq!(parsed.body, case["body"].as_str().unwrap(), "{content:?}");
        assert_eq!(
            parsed.error.is_some(),
            !case["error"].is_null(),
            "{content:?}"
        );
        if parsed.error.is_none() {
            assert_eq!(parsed.doc.to_value(), case["value"], "{content:?}");
        }
        let expected_scalars = case["scalars"].as_object().map(|map| {
            map.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                .collect::<Vec<_>>()
        });
        assert_eq!(scalar_frontmatter(content), expected_scalars, "{content:?}");

        // A no-op save keeps the file byte for byte. The TypeScript instead
        // re-formats (`01` becomes `1`, `[a, b]` becomes `[ a, b ]`), writes
        // LF fences in a CRLF file and drops a comment-only block.
        let serialized = serialize_file(&parsed);
        let npm_kept_bytes = case["serialized"].as_str() == Some(content);
        if content.ends_with("---") {
            assert_eq!(
                Some(serialized.as_str()),
                case["serialized"].as_str(),
                "{content:?}"
            );
        } else {
            assert_eq!(serialized, content, "{content:?}");
        }

        if let Some(expected) = case["edited_title"].as_str() {
            let mut edited = parse_file(content);
            set_value(
                &mut edited.doc,
                &[PathSegment::Key("title".into())],
                &json!("Edited"),
                SetOptions::default(),
            );
            let actual = serialize_file(&edited);
            let reread = |text: &str| parse_file(text).doc.to_value();
            assert_eq!(reread(&actual), reread(expected), "{content:?}");
            if npm_kept_bytes {
                assert_eq!(actual, expected, "{content:?}");
            }
        }
    }
}

#[test]
fn editing_one_line_of_crlf_frontmatter_keeps_its_line_ending() {
    let mut parsed = parse_file("---\r\nhero: x\r\n---\r\nBody\r\n");
    let path = [PathSegment::Key("hero".to_string())];
    set_value(&mut parsed.doc, &path, &json!("y"), SetOptions::default());
    assert_eq!(
        serialize_file(&parsed),
        "---\r\nhero: \"y\"\r\n---\r\nBody\r\n"
    );
}
