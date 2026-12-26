//! What a site's schemas mean for its files: matching, filenames, inferred
//! fields, starting values and validation. The types live in `crate::types`.

pub mod filename;
pub mod infer;
pub mod inherited;
pub mod languages;
pub mod matching;
pub mod names;
pub mod route;
pub(crate) mod template;
pub mod usage;
pub mod validate;
pub mod values;

use crate::types::{Collection, Field};
use serde_json::{Map, Value};
use validate::is_choice;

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

/// Whether a value of a field for blocks is of a kind that the field doesn't
/// list, or no block at all. Nobody knows what may be in it, so the form shows
/// it and leaves it alone. One that doesn't say its kind yet can get one.
pub fn is_unlisted_block(field: &Field, value: &Value) -> bool {
    let Some(key) = &field.options.block_key else {
        return false;
    };
    let kind = match value {
        Value::Null => return false,
        Value::Object(block) => block.get(key).filter(|kind| !kind.is_null()),
        _ => return true,
    };
    kind.is_some_and(|kind| {
        let mut fields = field.fields.iter().flatten();
        let known = fields.find(|field| field.name == *key);
        let known = known.and_then(|field| field.options.values.as_deref());
        !is_choice(known.unwrap_or_default(), kind)
    })
}

/// The same for all that a field has, which is a list for one that repeats. To
/// add to anything else would write over it.
pub fn has_no_blocks(field: &Field, value: &Value) -> bool {
    match field.is_list() {
        true => field.options.block_key.is_some() && !value.is_array() && !value.is_null(),
        false => is_unlisted_block(field, value),
    }
}
