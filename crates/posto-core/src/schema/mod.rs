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

use crate::types::{Collection, Field, UNSUPPORTED};
use serde_json::{Map, Value};
use std::borrow::Cow;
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

/// Whether a block is of a kind that its field doesn't list. Nobody knows what
/// may be in it. One that doesn't say its kind yet can get one.
fn is_unlisted_block(field: &Field, block: &Value) -> bool {
    let Some(key) = &field.options.block_key else {
        return false;
    };
    let kind = block.get(key).filter(|kind| !kind.is_null());
    kind.is_some_and(|kind| {
        let mut fields = field.fields.iter().flatten();
        let known = fields.find(|field| field.name == *key);
        let known = known.and_then(|field| field.options.values.as_deref());
        !is_choice(known.unwrap_or_default(), kind)
    })
}

/// Whether there's nothing in a value that writing another could lose.
pub fn is_nothing(value: &Value) -> bool {
    matches!(value, Value::Null) || value.as_str().is_some_and(str::is_empty)
}

/// The items that a list field has with this value. A single one that isn't in a
/// list is as good as a list of it: Hugo and Jekyll take `tags: news`, and so do
/// most templates. `None` when the value is no list at all.
pub fn list_items<'a>(field: &Field, value: &'a Value) -> Option<Cow<'a, [Value]>> {
    match value {
        Value::Array(items) => Some(Cow::Borrowed(items)),
        value if is_nothing(value) => Some(Cow::Borrowed(&[])),
        Value::Object(_) => None,
        // Only a list or an object can be in place of one of these.
        _ if matches!(field.kind.as_str(), "object" | UNSUPPORTED) => None,
        Value::String(text) if field.options.words == Some(true) => {
            Some(text.split_whitespace().map(Value::from).collect())
        }
        value => Some(Cow::Borrowed(std::slice::from_ref(value))),
    }
}

/// Whether a value has another shape than one of its field's has: no object
/// where fields belong, or a list or an object where a single value does. The
/// control for it would show nothing, and write over what's there. So the form
/// shows it as it is and leaves it alone, as it does a block of a kind that
/// isn't listed.
pub fn misfits_one(field: &Field, value: &Value) -> bool {
    match field.kind.as_str() {
        _ if is_nothing(value) => false,
        UNSUPPORTED => false,
        "object" => !value.is_object() || is_unlisted_block(field, value),
        _ => value.is_array() || value.is_object(),
    }
}

/// The same for all that a field has, which is a list for one that repeats.
pub fn misfits(field: &Field, value: &Value) -> bool {
    match field.is_list() {
        true => list_items(field, value).is_none(),
        false => misfits_one(field, value),
    }
}
