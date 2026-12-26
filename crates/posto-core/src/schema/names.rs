//! How fields are named: in templates and `sort`, where a dot can lead into an
//! object, and as keys, where one name can't be taken for another.

use crate::types::Field;
use serde_json::{Map, Value};
use std::collections::HashSet;

/// The ways a dot in a name can lead into an object: `a` with `b.c` in it, then
/// `a.b` with `c`.
pub(crate) fn splits(name: &str) -> impl Iterator<Item = (&str, &str)> {
    name.match_indices('.')
        .map(|(dot, _)| (&name[..dot], &name[dot + 1..]))
}

/// The value that a template or `sort` names: that of the field with the whole
/// name, or else the one a dot leads to.
pub fn value_named<'a>(values: &'a Map<String, Value>, name: &str) -> Option<&'a Value> {
    values.get(name).or_else(|| {
        splits(name).find_map(|(parent, rest)| value_named(values.get(parent)?.as_object()?, rest))
    })
}

/// The text of every value that [`value_named`] finds, by its name. `text` gets
/// the path to a value, and says nothing for a list or an object.
pub fn texts_by_name(
    values: &Map<String, Value>,
    text: &dyn Fn(&[&str], &Value) -> Option<String>,
) -> Vec<(String, String)> {
    named_texts(values, &[], text)
        .into_iter()
        .filter_map(|(name, text)| Some((name, text?)))
        .collect()
}

/// A name without a text still takes it from whatever a dot would lead to.
fn named_texts(
    values: &Map<String, Value>,
    path: &[&str],
    text: &dyn Fn(&[&str], &Value) -> Option<String>,
) -> Vec<(String, Option<String>)> {
    let mut named: Vec<(String, Option<String>)> = values
        .iter()
        .map(|(key, value)| (key.clone(), text(&[path, &[key.as_str()]].concat(), value)))
        .collect();
    let mut objects: Vec<_> = values
        .iter()
        .filter_map(|(key, value)| Some((key, value.as_object()?)))
        .collect();
    if objects.is_empty() {
        return named;
    }
    objects.sort_by_key(|(key, _)| key.matches('.').count());
    let mut taken: HashSet<String> = values.keys().cloned().collect();
    for (key, object) in objects {
        for (name, text) in named_texts(object, &[path, &[key.as_str()]].concat(), text) {
            let name = format!("{key}.{name}");
            if taken.insert(name.clone()) {
                named.push((name, text));
            }
        }
    }
    named
}

/// The field that such a name is for, after those it's in.
pub fn field_path_named<'a>(fields: &'a [Field], name: &str) -> Option<Vec<&'a Field>> {
    if let Some(field) = fields.iter().find(|field| field.name == name) {
        return Some(vec![field]);
    }
    splits(name).find_map(|(parent, rest)| {
        // Each branch of a union can have a field of this name.
        let mut parents = fields.iter().filter(|field| field.name == parent);
        parents.find_map(|parent| {
            let mut path = field_path_named(parent.fields.as_deref()?, rest)?;
            path.insert(0, parent);
            Some(path)
        })
    })
}

pub fn field_named<'a>(fields: &'a [Field], name: &str) -> Option<&'a Field> {
    field_path_named(fields, name)?.pop()
}

/// One key for a field and those it's in: `seo.title` for `title` in `seo`, and
/// `seo\.title` for a field with that whole name.
pub fn field_key<S: AsRef<str>>(names: &[S]) -> String {
    let escaped = |name: &S| name.as_ref().replace('\\', "\\\\").replace('.', "\\.");
    names.iter().map(escaped).collect::<Vec<_>>().join(".")
}

/// The names that [`field_key`] made a key of.
pub fn names_in_key(key: &str) -> Vec<String> {
    let mut names = vec![String::new()];
    let mut chars = key.chars();
    while let Some(char) = chars.next() {
        let char = match char {
            '.' => {
                names.push(String::new());
                continue;
            }
            '\\' => chars.next().unwrap_or('\\'),
            char => char,
        };
        names.last_mut().expect("starts with one").push(char);
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_whole_name_goes_before_a_path() {
        let values = json!({
            "seo": { "title": "nested", "a.b": 1, "empty": null },
            "seo.title": "whole",
            "og.meta": { "title": "in a dotted one" },
            "list": [{ "title": "x" }],
            "gone.title": null, "gone": { "title": "hidden" }
        });
        let named = |name: &str| value_named(values.as_object().unwrap(), name).cloned();
        assert_eq!(named("seo.title"), Some(json!("whole")));
        assert_eq!(named("seo.a.b"), Some(json!(1)));
        assert_eq!(named("og.meta.title"), Some(json!("in a dotted one")));
        assert_eq!(named("gone.title"), Some(json!(null)));
        let text = |_: &[&str], value: &Value| match value {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => Some(number.to_string()),
            _ => None,
        };
        let texts = texts_by_name(values.as_object().unwrap(), &text);
        for (name, text) in &texts {
            assert_eq!(
                named(name).map(|value| value.to_string().replace('"', "")),
                Some(text.clone())
            );
        }
        let names: Vec<_> = texts.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["seo.title", "seo.a.b", "og.meta.title"]);
        for missing in ["seo.nope", "list.title", "seo.title.x", "", "."] {
            assert_eq!(named(missing), None, "{missing}");
        }

        let fields: Vec<Field> = serde_json::from_value(json!([
            { "name": "seo", "type": "object", "fields": [
                { "name": "title", "type": "string" }, { "name": "a.b", "type": "number" }] },
            { "name": "seo.title", "type": "text" }
        ]))
        .unwrap();
        let kind = |name: &str| Some(field_named(&fields, name)?.kind.as_str());
        assert_eq!(kind("seo.title"), Some("text"));
        assert_eq!(kind("seo.a.b"), Some("number"));
        assert_eq!(kind("seo.b"), None);
    }

    #[test]
    fn keys_tell_a_dotted_name_from_a_path() {
        for (names, key) in [
            (vec!["title"], "title"),
            (vec!["seo", "title"], "seo.title"),
            (vec!["seo.title"], r"seo\.title"),
            (vec![r"a\", "b.c"], r"a\\.b\.c"),
            (vec!["a", ""], "a."),
        ] {
            assert_eq!(field_key(&names), key);
            assert_eq!(names_in_key(key), names);
        }
    }
}
