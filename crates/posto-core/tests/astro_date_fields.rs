//! How date schemas become fields. The frontmatter
//! output those fields produce is checked with the frontmatter writer.

use posto_core::project::schemas::json_schema::schema_fields;
use posto_core::schema::plain_date_field;
use posto_core::{Field, FieldOptions};
use serde_json::{json, Value};

const ISO_DATE_PATTERN: &str = r"^(?:\d{4}-(?:0[1-9]|1[0-2])-(?:0[1-9]|[12]\d|3[01]))$";

fn schema(properties: Value) -> String {
    let required: Vec<String> = properties.as_object().unwrap().keys().cloned().collect();
    json!({ "type": "object", "properties": properties, "required": required }).to_string()
}

fn first(source: &str) -> Field {
    schema_fields(source, false).unwrap().remove(0)
}

fn quoted() -> FieldOptions {
    FieldOptions {
        quoted: Some(true),
        ..FieldOptions::default()
    }
}

#[test]
fn real_dates_become_plain_scalar_date_fields() {
    // Astro's toJSONSchema override rewrites real dates as a bare date-time.
    let field = first(&schema(
        json!({ "publish_date": { "type": "string", "format": "date-time" } }),
    ));
    assert_eq!(
        (field.name.as_str(), field.kind.as_str()),
        ("publish_date", "date")
    );
    assert!(plain_date_field(Some(&field)));
}

#[test]
fn string_dates_keep_their_quotes() {
    let field = first(&schema(
        json!({ "publish_date": { "type": "string", "format": "date", "pattern": ISO_DATE_PATTERN } }),
    ));
    assert_eq!(
        (field.kind.as_str(), field.options.clone()),
        ("date", quoted())
    );
    assert!(!plain_date_field(Some(&field)));
}

#[test]
fn iso_datetimes_keep_their_quotes_despite_the_date_time_format() {
    let field = first(&schema(
        json!({ "publish_date": { "type": "string", "format": "date-time", "pattern": "^\\d{4}-" } }),
    ));
    let expected = FieldOptions {
        time: Some(true),
        ..quoted()
    };
    assert_eq!((field.kind.as_str(), field.options), ("date", expected));
}

#[test]
fn optional_string_dates_unwrap_to_the_same_quoted_marker() {
    let field = first(
        &json!({
            "type": "object",
            "properties": {
                "updated_at": {
                    "anyOf": [{ "type": "string", "format": "date", "pattern": ISO_DATE_PATTERN }, { "type": "null" }],
                },
            },
        })
        .to_string(),
    );
    assert_eq!(
        (field.kind.as_str(), field.options, field.required),
        ("date", quoted(), None)
    );
}
