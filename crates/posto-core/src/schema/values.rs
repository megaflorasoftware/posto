//! The values fields start with, and what's left in the file when one is
//! cleared.

use super::field_applies;
use super::validate::validate_value;
use crate::js::number_string;
use crate::types::{Field, ListOption, Scalar};
use serde_json::{Map, Value};

/// What something typed is, in a field that takes several kinds of value. One
/// that was a number stays one for as long as the text is a number, and so does
/// `true`. Otherwise it's the first kind that the field takes it as, text
/// before others.
pub fn value_of_text(field: &Field, text: &str, before: Option<Scalar>) -> Value {
    let written = Value::from(text);
    let Some(kinds) = &field.options.types else {
        return written;
    };
    let read = |kind: Scalar| match kind {
        Scalar::String => Some(written.clone()),
        Scalar::Number => {
            let number = text
                .parse::<f64>()
                .ok()
                .filter(|number| number.is_finite())?;
            // `5.` and `1e3` are still being typed, or meant as text.
            (number_string(number) == text).then(|| number_value(number))
        }
        Scalar::Boolean => text.parse::<bool>().ok().map(Value::Bool),
    };
    let kept = before.filter(|kind| *kind != Scalar::String && kinds.contains(kind));
    if let Some(value) = kept.and_then(read) {
        return value;
    }
    let all = [Scalar::String, Scalar::Number, Scalar::Boolean];
    let taken = all.into_iter().filter(|kind| kinds.contains(kind));
    taken
        .filter_map(read)
        .find(|value| validate_value(field, value).is_none())
        .unwrap_or(written)
}

/// `Number(value)` stored the way JavaScript prints it: integers without a
/// decimal point.
pub fn number_value(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 9_007_199_254_740_992.0 {
        Value::from(number as i64)
    } else {
        serde_json::Number::from_f64(number).map_or(Value::Null, Value::Number)
    }
}

/// What a required field holds while it's empty: `null` where the schema takes
/// it, else an empty value of its kind. `None` when nothing empty is valid, as
/// for a number.
pub fn empty_value(field: &Field) -> Option<Value> {
    if field.options.empty_as_null == Some(true) {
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
        "object" => return Some(Value::Object(new_object(field))),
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
pub fn starting_value(field: &Field, record: &Map<String, Value>) -> Option<Value> {
    if !field_applies(field, record) {
        return None;
    }
    if let Some(default) = field.default.as_ref().filter(|default| !default.is_null()) {
        return Some(default.clone());
    }
    // `z.any()` has to be there too, whatever it holds.
    let expected = field.required == Some(true) || field.options.empty_as_null == Some(true);
    expected.then(|| empty_value(field)).flatten()
}

/// The keys a new object for `field` starts with.
pub fn new_object(field: &Field) -> Map<String, Value> {
    filled(field, Map::new())
}

/// The keys a new block of one kind starts with.
pub fn new_block(field: &Field, kind: &Value) -> Map<String, Value> {
    let key = field.options.block_key.iter();
    let kind = key.map(|key| (key.clone(), kind.clone()));
    filled(field, kind.collect())
}

fn filled(field: &Field, mut object: Map<String, Value>) -> Map<String, Value> {
    for child in field.fields.iter().flatten() {
        if object.contains_key(&child.name) {
            continue;
        }
        if let Some(value) = starting_value(child, &object) {
            object.insert(child.name.clone(), value);
        }
    }
    object
}
