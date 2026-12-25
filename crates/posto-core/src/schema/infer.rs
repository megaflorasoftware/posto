//! Fields for files in no collection, from the values they already have.

use crate::document::is_date_text;
use crate::types::{Field, ListOption};
use serde_json::{Map, Value};

fn field(name: &str, kind: &str) -> Field {
    Field {
        name: name.to_string(),
        kind: kind.to_string(),
        ..Field::default()
    }
}

fn infer_field(name: &str, value: Option<&Value>) -> Field {
    match value {
        Some(Value::Array(array)) => {
            let items: Vec<&Value> = array
                .iter()
                .filter(|item| !item.is_null() && !item.is_array())
                .collect();
            if !array.is_empty() && items.is_empty() {
                // Arrays of arrays (or all-null) have no editable item shape.
                return Field {
                    list: Some(ListOption::Enabled(true)),
                    ..field(name, "text")
                };
            }
            let objects: Vec<&Map<String, Value>> =
                items.iter().filter_map(|item| item.as_object()).collect();
            if let Some(first) = objects.first() {
                // Union of keys across items, so sparse objects stay fully editable.
                let mut keys: Vec<&String> = Vec::new();
                for item in &objects {
                    for key in item.keys() {
                        if !keys.contains(&key) {
                            keys.push(key);
                        }
                    }
                }
                return Field {
                    list: Some(ListOption::Enabled(true)),
                    fields: Some(
                        keys.into_iter()
                            .map(|key| infer_field(key, first.get(key)))
                            .collect(),
                    ),
                    ..field(name, "object")
                };
            }
            Field {
                list: Some(ListOption::Enabled(true)),
                ..infer_field(name, items.first().copied())
            }
        }
        Some(Value::Object(object)) => Field {
            fields: Some(
                object
                    .iter()
                    .map(|(key, child)| infer_field(key, Some(child)))
                    .collect(),
            ),
            ..field(name, "object")
        },
        Some(Value::Bool(_)) => field(name, "boolean"),
        Some(Value::Number(_)) => field(name, "number"),
        Some(Value::String(text)) if text.contains('\n') => field(name, "text"),
        Some(Value::String(text)) if is_date_text(text) => field(name, "date"),
        _ => field(name, "string"),
    }
}

/// Builds a field list from the shape of existing frontmatter, for markdown
/// files in no collection. Every key becomes editable; no
/// validation attributes are inferred.
pub fn infer_fields(values: &Map<String, Value>) -> Vec<Field> {
    values
        .iter()
        .map(|(name, value)| infer_field(name, Some(value)))
        .collect()
}
