//! Values that files get from somewhere else in the site, such as a folder's
//! data file. A form says what they are and where they come from. They're
//! never written into a file.

use crate::js::glob_match;
use crate::project::folders::is_within;
use crate::types::{Collection, Field, Inherited, InheritedValues};
use serde_json::{Map, Value};

impl InheritedValues {
    /// Whether a file, relative to the site, gets them.
    pub(crate) fn applies_to(&self, path: &str) -> bool {
        is_for(&self.path, path)
    }
}

/// Whether a file is in a folder, or in what a glob names.
pub(crate) fn is_for(place: &str, path: &str) -> bool {
    if place.contains('*') {
        return glob_match(place, path) || glob_match(&format!("{place}/**"), path);
    }
    place.is_empty() || is_within(path, place)
}

/// The collection as it is for one file: its fields know what this file
/// inherits.
pub fn for_file(collection: &Collection, root: &str, file_path: &str) -> Collection {
    let mut collection = collection.clone();
    let path = file_path.strip_prefix(root).unwrap_or(file_path);
    let path = path.trim_start_matches('/');
    for given in collection.inherited.take().into_iter().flatten() {
        if given.applies_to(path) {
            inherit(&mut collection.fields, &given.values, &given);
        }
    }
    collection
}

fn inherit(fields: &mut [Field], values: &Map<String, Value>, given: &InheritedValues) {
    for field in fields {
        let Some(value) = values.get(&field.name) else {
            continue;
        };
        if let (Value::Object(values), Some(fields), false) =
            (value, &mut field.fields, field.list.is_some())
        {
            inherit(fields, values, given);
            continue;
        }
        let joined = given.joined.contains(&field.name);
        let known = field.options.inherited.take().filter(|_| joined);
        let value = match (known, value) {
            (_, Value::Null) => None,
            (Some(known), value) => Some(both(known.value, value)),
            (None, value) => Some(value.clone()),
        };
        // Editing a part of a list that's only there by default would write all
        // of it.
        let scalar = matches!(
            value,
            Some(Value::Bool(_) | Value::Number(_) | Value::String(_))
        );
        field.options.build_default = value.clone().filter(|_| scalar && !field.is_list());
        field.options.inherited = Some(Inherited {
            value,
            source: given.source.clone(),
            joined,
        });
    }
}

/// Two values as one list, without repeating any.
fn both(first: Option<Value>, second: &Value) -> Value {
    let mut all: Vec<Value> = Vec::new();
    for value in first.iter().chain([second]) {
        let items = match value {
            Value::Array(items) => items.as_slice(),
            value => std::slice::from_ref(value),
        };
        for item in items {
            if !all.contains(item) {
                all.push(item.clone());
            }
        }
    }
    Value::Array(all)
}
