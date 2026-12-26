//! What a site's schemas mean for its files: matching, filenames, inferred
//! fields, starting values and validation. The types live in `crate::types`.

pub mod filename;
pub mod infer;
pub mod inherited;
pub mod matching;
pub mod names;
pub mod usage;
pub mod validate;
pub mod values;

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
