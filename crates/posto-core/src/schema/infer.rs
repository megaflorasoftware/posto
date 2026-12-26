//! Fields for files in no collection, from the values they already have.

use crate::document::is_date_text;
use crate::types::{Field, FieldOptions, ListOption, Scalar, UNSUPPORTED};
use serde_json::{Map, Value};

fn field(name: &str, kind: &str) -> Field {
    Field {
        name: name.to_string(),
        kind: kind.to_string(),
        ..Field::default()
    }
}

/// The field for values that several objects have under one key. One control
/// has to fit all of them, so those of different shapes get none.
fn infer_field(name: &str, values: &[&Value]) -> Field {
    let values: Vec<&Value> = values.iter().copied().filter(|v| !v.is_null()).collect();
    let Some(first) = values.first() else {
        return field(name, "string");
    };
    let all = |is: fn(&Value) -> bool| values.iter().all(|value| is(value));
    match first {
        Value::Array(_) if all(Value::is_array) => {
            let items = values.iter().filter_map(|value| value.as_array()).flatten();
            infer_list(name, &items.collect::<Vec<_>>())
        }
        Value::Object(_) if all(Value::is_object) => {
            let objects = values.iter().filter_map(|value| value.as_object());
            Field {
                fields: Some(infer_objects(&objects.collect::<Vec<_>>())),
                ..field(name, "object")
            }
        }
        _ if values.iter().any(|v| v.is_array() || v.is_object()) => field(name, UNSUPPORTED),
        Value::Bool(_) if all(Value::is_boolean) => field(name, "boolean"),
        Value::Number(_) if all(Value::is_number) => field(name, "number"),
        _ if all(Value::is_string) => {
            let is = |test: fn(&str) -> bool| values.iter().all(|v| v.as_str().is_some_and(test));
            if values
                .iter()
                .any(|v| v.as_str().is_some_and(|text| text.contains('\n')))
            {
                field(name, "text")
            } else if is(is_date_text) {
                field(name, "date")
            } else {
                field(name, "string")
            }
        }
        // Each keeps its own kind when it's edited.
        _ => {
            let kinds = [Scalar::String, Scalar::Number, Scalar::Boolean];
            let has = |kind: &Scalar| values.iter().any(|value| Scalar::of(value) == Some(*kind));
            Field {
                options: FieldOptions {
                    types: Some(kinds.into_iter().filter(has).collect()),
                    ..FieldOptions::default()
                },
                ..field(name, "string")
            }
        }
    }
}

/// A list of these items. Lists of lists have no control: one for text would
/// write it over a list.
fn infer_list(name: &str, items: &[&Value]) -> Field {
    let item = match items.iter().all(|item| item.is_null()) && !items.is_empty() {
        true => field(name, "text"),
        false => infer_field(name, items),
    };
    if item.is_list() || item.kind == UNSUPPORTED {
        return field(name, UNSUPPORTED);
    }
    Field {
        list: Some(ListOption::Enabled(true)),
        ..item
    }
}

/// The keys of all of these, so sparse objects stay fully editable.
fn infer_objects(objects: &[&Map<String, Value>]) -> Vec<Field> {
    let mut keys: Vec<&String> = Vec::new();
    for key in objects.iter().flat_map(|object| object.keys()) {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys.into_iter()
        .map(|key| {
            let values: Vec<_> = objects
                .iter()
                .filter_map(|object| object.get(key))
                .collect();
            infer_field(key, &values)
        })
        .collect()
}

/// Builds a field list from the shape of existing frontmatter, for markdown
/// files in no collection. Every key becomes editable, unless its value has a
/// shape without a control; no validation attributes are inferred.
pub fn infer_fields(values: &Map<String, Value>) -> Vec<Field> {
    infer_objects(&[values])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kinds(values: Value) -> Vec<String> {
        let fields = infer_fields(values.as_object().unwrap());
        fn shown(field: &Field) -> String {
            let list = if field.is_list() { "[]" } else { "" };
            let inside: Vec<_> = field.fields.iter().flatten().map(shown).collect();
            let inside = match inside.is_empty() {
                true => String::new(),
                false => format!("({})", inside.join(" ")),
            };
            format!("{}:{}{inside}{list}", field.name, field.kind)
        }
        fields.iter().map(shown).collect()
    }

    #[test]
    fn lists_of_lists_are_never_edited_as_text() {
        assert_eq!(
            kinds(json!({
                "matrix": [[1, 2], [3, 4]],
                "empty": [[]],
                "some": [1, [2, 3]],
                "deep": { "rows": [["a"]] },
                "items": [{ "cells": [["a"]] }],
                "list": [1, 2],
                "nothing": [],
                "gaps": [null],
            })),
            [
                "matrix:unsupported",
                "empty:unsupported",
                "some:unsupported",
                "deep:object(rows:unsupported)",
                "items:object(cells:unsupported)[]",
                "list:number[]",
                "nothing:string[]",
                "gaps:text[]",
            ]
        );
    }

    /// The field of a list goes for each of its items.
    #[test]
    fn a_list_field_fits_all_of_its_items() {
        assert_eq!(
            kinds(json!({
                "links": [{ "url": "/a" }, "/b"],
                "same": [{ "a": 1 }, { "a": 2, "b": true }],
                "other": [{ "a": 1 }, { "a": ["x"] }],
                "dates": ["2024-01-02", "soon"],
            })),
            [
                "links:unsupported",
                "same:object(a:number b:boolean)[]",
                "other:object(a:unsupported)[]",
                "dates:string[]",
            ]
        );
        let mixed = infer_fields(json!({ "mixed": ["a", 1] }).as_object().unwrap());
        let types = mixed[0].options.types.as_deref();
        assert_eq!(types, Some(&[Scalar::String, Scalar::Number][..]));
    }
}
