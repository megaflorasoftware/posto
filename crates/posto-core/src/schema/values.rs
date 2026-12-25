//! The values fields start with, and what's left in the file when one is
//! cleared.

use super::field_applies;
use super::validate::validate_value;
use crate::types::{Field, ListOption, UNSUPPORTED};
use serde_json::{Map, Value};

/// What a required field holds while it's empty: `null` where the schema takes
/// it, else an empty value of its kind. `None` when nothing empty is valid, as
/// for a number. `nulls` is whether the file's format has them; TOML doesn't.
pub fn empty_value(field: &Field, nulls: bool) -> Option<Value> {
    if nulls && field.options.empty_as_null == Some(true) {
        return Some(Value::Null);
    }
    if field.is_list() {
        let least = match field.list {
            Some(ListOption::Limits { min, .. }) => min.unwrap_or(0.0),
            _ => 0.0,
        };
        return (least <= 0.0).then(|| Value::Array(Vec::new()));
    }
    let value = match field.kind.as_str() {
        "string" | "text" => Value::String(String::new()),
        "boolean" => Value::Bool(false),
        "object" => return Some(Value::Object(new_object(field, nulls))),
        // The one choice there is.
        "select" => match field.options.values.as_deref() {
            Some([only @ (Value::String(_) | Value::Number(_) | Value::Bool(_))]) => only.clone(),
            _ => return None,
        },
        _ => return None,
    };
    validate_value(field, &value).is_none().then_some(value)
}

/// What a key says in something new: the field's default, or an empty value if
/// it's required. `None` leaves it out: it's optional, or only the user can
/// give it a value.
pub fn starting_value(field: &Field, record: &Map<String, Value>, nulls: bool) -> Option<Value> {
    if field.kind == UNSUPPORTED || !field_applies(field, record) {
        return None;
    }
    if let Some(default) = field.default.as_ref().filter(|default| !default.is_null()) {
        return Some(default.clone());
    }
    let expected = field.required == Some(true) || field.options.empty_as_null == Some(true);
    expected.then(|| empty_value(field, nulls)).flatten()
}

/// The keys a new object for `field` starts with.
pub fn new_object(field: &Field, nulls: bool) -> Map<String, Value> {
    let mut object = Map::new();
    for child in field.fields.iter().flatten() {
        if let Some(value) = starting_value(child, &object, nulls) {
            object.insert(child.name.clone(), value);
        }
    }
    object
}
