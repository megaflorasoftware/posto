//! What a site's schemas mean for its files: matching, filenames, inferred
//! fields and validation. The types live in `crate::types`.

pub mod filename;
pub mod infer;
pub mod inherited;
pub mod matching;
pub mod validate;

use crate::types::{Collection, Field};
use serde_json::{Map, Value};

/// Fields that render in the form: everything except the special `body` key.
pub fn frontmatter_fields(entry: &Collection) -> Vec<&Field> {
    entry
        .fields
        .iter()
        .filter(|field| field.name != "body")
        .collect()
}

/// True when a `date` field's well-formed timestamps should be written as
/// plain YAML scalars so date-typed schemas receive real dates. Fields with
/// `options.quoted` are string-backed (Astro's `z.string().date()`) and keep
/// their quotes, since a bare `2026-08-06` would parse as a timestamp.
pub fn plain_date_field(field: Option<&Field>) -> bool {
    field.is_some_and(|field| field.kind == "date" && field.options.quoted != Some(true))
}

/// Whether a field is part of `record`, the object it would be in. Fields of
/// another branch of a union aren't.
pub fn field_applies(field: &Field, record: &Map<String, Value>) -> bool {
    field.options.when.as_ref().is_none_or(|condition| {
        record
            .get(&condition.field)
            .is_some_and(|value| condition.values.contains(value))
    })
}

/// What a file has to say about a key it doesn't have: the schema's default,
/// or `null` where the key is required and may be empty. `record` is the
/// object the key would be in.
pub fn missing_value(field: &Field, record: &Map<String, Value>) -> Option<Value> {
    if !field_applies(field, record) {
        return None;
    }
    let null = || (field.options.empty_as_null == Some(true)).then_some(Value::Null);
    field.default.clone().or_else(null)
}
