//! Form helpers shared by the frontmatter form, the data-entry form and the
//! new-entry draft. Ported from `formModel.ts`.

use posto_core::js::scalar_string;
use posto_core::pagescms::frontmatter::{get_value, set_value, SetOptions};
use posto_core::project::entry_ids::EntryIdSource;
use posto_core::schema::filename::expand_field_template;
use posto_core::schema::{field_applies, plain_date_field};
use posto_core::yaml::{js_value, YamlDoc};
use posto_core::{
    Collection, Field, FileEntry, IdScheme, PathSegment, TemplateEditBehavior, UNSUPPORTED,
};
use regex::{Captures, Regex};
use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

/// The schema field a value path lands on. List indices stay on the list's
/// own field. `None` for paths the schema doesn't know.
pub fn field_at<'a>(fields: &'a [Field], path: &[PathSegment]) -> Option<&'a Field> {
    let mut scope = fields;
    let mut found = None;
    for segment in path {
        let PathSegment::Key(key) = segment else {
            continue;
        };
        let field = scope.iter().find(|field| field.name == *key)?;
        scope = field.fields.as_deref().unwrap_or_default();
        found = Some(field);
    }
    found
}

/// [`field_at`] for the values a form holds, which decide between the
/// branches of a union.
pub fn field_for<'a>(
    fields: &'a [Field],
    values: &Map<String, Value>,
    path: &[PathSegment],
) -> Option<&'a Field> {
    let empty = Map::new();
    let mut scope = fields;
    let mut value: Option<&Value> = None;
    let mut found: Option<&Field> = None;
    for segment in path {
        match segment {
            PathSegment::Key(key) => {
                let record = match found {
                    None => values,
                    Some(_) => value.and_then(Value::as_object).unwrap_or(&empty),
                };
                let field = scope
                    .iter()
                    .find(|field| field.name == *key && field_applies(field, record))?;
                scope = field.fields.as_deref().unwrap_or_default();
                found = Some(field);
                value = record.get(key);
            }
            PathSegment::Index(index) => value = value.and_then(|value| value.get(index)),
        }
    }
    found
}

/// A document's top-level map as plain values; empty for anything else.
pub fn plain_values(doc: &YamlDoc) -> Map<String, Value> {
    match doc.to_value() {
        Value::Object(values) => values,
        _ => Map::new(),
    }
}

/// What a file has to say about a key it doesn't have: the schema's default,
/// or `null` where the key is required and may be empty.
pub fn missing_value(field: &Field, record: &Map<String, Value>) -> Option<Value> {
    if !field_applies(field, record) {
        return None;
    }
    let null = || (field.options.empty_as_null == Some(true)).then_some(Value::Null);
    field.default.clone().or_else(null)
}

/// Writes schema defaults for absent keys, recursing into present objects
/// that aren't lists. Forms run this on the first real edit, so opening a
/// file never changes it.
pub fn materialize_defaults(doc: &mut YamlDoc, fields: &[Field], base: &[PathSegment]) {
    let record = match base {
        [] => plain_values(doc),
        base => match get_value(doc, base) {
            Some(Value::Object(record)) => record,
            _ => Map::new(),
        },
    };
    for field in fields {
        if field.name == "body" {
            continue;
        }
        let mut path = base.to_vec();
        path.push(PathSegment::Key(field.name.clone()));
        if get_value(doc, &path).is_none() {
            if let Some(value) = missing_value(field, &record) {
                let options = SetOptions {
                    date_field: plain_date_field(Some(field)),
                };
                set_value(doc, &path, &value, options);
            }
        } else if field.kind == "object" && !field.is_list() {
            if let Some(children) = &field.fields {
                materialize_defaults(doc, children, &path);
            }
        }
    }
}

/// Fields whose value a collection template controls, in `.posto` order.
pub(crate) fn controlled_templates(entry: Option<&Collection>) -> Vec<(&str, &str)> {
    entry
        .and_then(|entry| entry.field_schemas.as_ref())
        .into_iter()
        .flatten()
        .filter(|(name, schema)| {
            name != "filename" && schema.edit_behavior == TemplateEditBehavior::Controlled
        })
        .filter_map(|(name, schema)| {
            let template = schema
                .template
                .as_deref()
                .filter(|template| !template.is_empty())?;
            Some((name.as_str(), template))
        })
        .collect()
}

pub(crate) fn dotted_path(name: &str) -> Vec<PathSegment> {
    name.split('.')
        .map(|part| PathSegment::Key(part.to_string()))
        .collect()
}

/// Recomputes every controlled field after an edit. Repeated passes let
/// controlled fields feed one another.
pub fn apply_controlled_templates(doc: &mut YamlDoc, entry: Option<&Collection>) {
    let controlled = controlled_templates(entry);
    for _ in 0..=controlled.len() {
        let mut changed = false;
        for (name, template) in &controlled {
            let Some(expanded) = expand_field_template(template, &plain_values(doc)) else {
                continue;
            };
            let path = dotted_path(name);
            let expanded = Value::String(expanded);
            if get_value(doc, &path).as_ref() == Some(&expanded) {
                continue;
            }
            set_value(doc, &path, &expanded, SetOptions::default());
            changed = true;
        }
        if !changed {
            break;
        }
    }
}

/// `String(value)` for scalars; empty for anything else.
pub fn as_string(value: Option<&Value>) -> String {
    value.map(scalar_string).unwrap_or_default()
}

/// `??`: an absent or null default counts as none.
fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|value| !value.is_null())
}

/// The value a newly added list item starts with, built from nested
/// defaults.
pub fn new_item_value(field: &Field) -> Value {
    if field.kind == "object" {
        let mut item = Map::new();
        for child in field.fields.iter().flatten() {
            // Keys the build fills in, or nobody can give a value here.
            if child.options.build_default.is_some()
                || child.kind == UNSUPPORTED
                || !field_applies(child, &item)
            {
                continue;
            }
            let value = match present(child.default.as_ref()) {
                Some(default) => default.clone(),
                None if child.options.empty_as_null == Some(true) => Value::Null,
                None if child.kind == "object" => new_item_value(child),
                None => Value::String(String::new()),
            };
            item.insert(child.name.clone(), value);
        }
        // Built as a JavaScript object, so index-like keys come first.
        return js_value(&Value::Object(item));
    }
    // Differs from the TypeScript on purpose: a list's default is the whole
    // list, and adding an item put that list inside itself.
    present(field.default.as_ref())
        .filter(|default| !default.is_array())
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()))
}

/// One choice in a select.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SelectValue {
    pub value: String,
    pub label: String,
}

/// A select field's choices: `options.values` as strings, or objects with
/// `value` (or `name`) and `label`.
pub fn select_values(field: &Field) -> Vec<SelectValue> {
    field
        .options
        .values
        .iter()
        .flatten()
        .map(|item| match item {
            Value::Object(object) => {
                let value = as_string(present(object.get("value")).or(object.get("name")));
                let label = as_string(object.get("label"));
                SelectValue {
                    label: if label.is_empty() {
                        value.clone()
                    } else {
                        label
                    },
                    value,
                }
            }
            Value::Array(_) => SelectValue {
                value: String::new(),
                label: String::new(),
            },
            other => SelectValue {
                value: scalar_string(other),
                label: scalar_string(other),
            },
        })
        .collect()
}

/// The value a choice stands for, in its own type: `1` for a number, not
/// `"1"`.
pub(crate) fn select_value(field: &Field, choice: &str) -> Option<Value> {
    let mut values = field
        .options
        .values
        .iter()
        .flatten()
        .map(|item| match item {
            Value::Object(object) => present(object.get("value")).or(object.get("name")),
            item => Some(item),
        });
    values
        .find(|value| as_string(*value) == choice)
        .flatten()
        .cloned()
}

/// `text.slice(count)` counting UTF-16 units, as JavaScript does.
pub(crate) fn js_slice_from(text: &str, count: usize) -> String {
    let mut units = 0;
    for (index, c) in text.char_indices() {
        if units >= count {
            return text[index..].to_string();
        }
        units += c.len_utf16();
    }
    String::new()
}

pub(crate) fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `path` relative to `root` the way the TypeScript slices it.
pub(crate) fn root_relative(root: &str, path: &str) -> String {
    js_slice_from(path, utf16_len(root) + 1)
}

/// Expands a reference `value`/`label` template for one file:
/// `{name}` (with extension), `{path}` (from the site root), `{filename}`
/// (without extension), `{extension}` and `{primary}` (the title when known,
/// else the filename). Unknown tokens expand to nothing.
pub fn reference_template(template: &str, root: &str, file: &FileEntry) -> String {
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{([^}]+)\}").expect("token"));
    let dot = file.name.rfind('.').filter(|dot| *dot > 0);
    let bare = dot.map_or(file.name.as_str(), |dot| &file.name[..dot]);
    TOKEN
        .replace_all(template, |captures: &Captures| match &captures[1] {
            "name" => file.name.clone(),
            "path" => root_relative(root, &file.path),
            "filename" => bare.to_string(),
            "extension" => dot.map_or(String::new(), |dot| file.name[dot + 1..].to_string()),
            "primary" => file.title.clone().unwrap_or_else(|| bare.to_string()),
            _ => String::new(),
        })
        .into_owned()
}

/// The choices a file reference field offers, in sidebar order, without
/// repeated values. `files` should already carry titles and `.posto`
/// ordering.
pub fn reference_options(
    files: &[FileEntry],
    field: &Field,
    collection: Option<&Collection>,
    root: &str,
    entry_ids: Option<&dyn EntryIdSource>,
) -> Vec<SelectValue> {
    // Astro `reference()` frontmatter holds the entry id, not a path; ids
    // follow Astro's default `generateId` rules.
    let framework = match (field.options.id_scheme, entry_ids, collection) {
        (Some(IdScheme::Framework), Some(ids), Some(collection)) => {
            Some((ids, format!("{root}/{}/", collection.path)))
        }
        _ => None,
    };
    let mut seen = HashSet::new();
    let mut options = Vec::new();
    for file in files {
        let value = match &framework {
            Some((ids, base)) => match &file.data_entry {
                Some(entry) => entry.id.clone(),
                None => {
                    let slug = file
                        .frontmatter
                        .as_ref()
                        .and_then(|frontmatter| frontmatter.get("slug"))
                        .map(String::as_str);
                    ids.derive(&js_slice_from(&file.path, utf16_len(base)), slug)
                }
            },
            // Without a template, the path from the site root.
            None => match &field.options.value {
                Some(template) => reference_template(template, root, file),
                None => root_relative(root, &file.path),
            },
        };
        let label = match &field.options.label {
            Some(template) => reference_template(template, root, file),
            None => file.title.clone().unwrap_or_else(|| file.name.clone()),
        };
        let label = if label.is_empty() {
            file.name.clone()
        } else {
            label
        };
        if value.is_empty() || !seen.insert(value.clone()) {
            continue;
        }
        options.push(SelectValue { value, label });
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::project::entry_ids::PATH_ENTRY_IDS;
    use posto_core::FieldTemplateSchema;
    use serde_json::json;

    fn field(value: Value) -> Field {
        serde_json::from_value(value).expect("field")
    }

    fn file(name: &str, title: Option<&str>) -> FileEntry {
        FileEntry {
            name: name.into(),
            path: format!("/site/src/content/authors/{name}"),
            title: title.map(str::to_string),
            ..FileEntry::default()
        }
    }

    #[test]
    fn finds_the_field_a_path_lands_on() {
        let fields = vec![field(json!({
            "name": "gallery", "type": "object", "list": true,
            "fields": [{"name": "src", "type": "image"}]
        }))];
        let path: Vec<PathSegment> = vec!["gallery".into(), 0.into(), "src".into()];
        assert_eq!(
            field_at(&fields, &path).map(|f| f.kind.as_str()),
            Some("image")
        );
        assert_eq!(field_at(&fields, &["missing".into()]), None);
    }

    #[test]
    fn new_items_start_from_nested_defaults() {
        let list = field(json!({
            "name": "links", "type": "object", "list": true,
            "fields": [
                {"name": "label", "type": "string"},
                {"name": "kind", "type": "string", "default": "web"},
                {"name": "meta", "type": "object", "fields": [{"name": "rel", "type": "string"}]},
                {"name": "none", "type": "string", "default": null}
            ]
        }));
        assert_eq!(
            new_item_value(&list),
            json!({"label": "", "kind": "web", "meta": {"rel": ""}, "none": ""})
        );
        assert_eq!(
            new_item_value(&field(json!({"name": "tags", "type": "string"}))),
            json!("")
        );
        let empty = json!({"name": "tags", "type": "string", "list": true, "default": []});
        assert_eq!(new_item_value(&field(empty)), json!(""));
    }

    #[test]
    fn select_values_accept_strings_and_objects() {
        let select = field(json!({
            "name": "x", "type": "select",
            "options": {"values": ["a", 2, {"value": "b", "label": "Bee"}, {"name": "c"}, {"value": null, "name": "d"}, null]}
        }));
        let values: Vec<_> = select_values(&select)
            .into_iter()
            .map(|option| (option.value, option.label))
            .collect();
        let pairs = |items: &[(&str, &str)]| {
            items
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            values,
            pairs(&[
                ("a", "a"),
                ("2", "2"),
                ("b", "Bee"),
                ("c", "c"),
                ("d", "d"),
                ("", "")
            ])
        );
    }

    #[test]
    fn reference_templates_expand_file_tokens() {
        let ada = file("ada.md", Some("Ada"));
        assert_eq!(
            reference_template(
                "{filename}|{extension}|{primary}|{path}|{nope}",
                "/site",
                &ada
            ),
            "ada|md|Ada|src/content/authors/ada.md|"
        );
        let dotfile = file(".env", None);
        assert_eq!(
            reference_template("{filename}.{extension}", "/site", &dotfile),
            ".env."
        );
    }

    #[test]
    fn reference_options_dedupe_and_fall_back_to_names() {
        let reference = field(
            json!({"name": "author", "type": "reference", "options": {"collection": "authors"}}),
        );
        let files = [
            file("ada.md", Some("Ada")),
            file("ada.md", None),
            file("bob.md", Some("")),
        ];
        let options = reference_options(&files, &reference, None, "/site", None);
        assert_eq!(
            options,
            [
                SelectValue {
                    value: "src/content/authors/ada.md".into(),
                    label: "Ada".into()
                },
                SelectValue {
                    value: "src/content/authors/bob.md".into(),
                    label: "bob.md".into()
                },
            ]
        );
    }

    #[test]
    fn framework_references_store_entry_ids() {
        let reference = field(json!({
            "name": "author", "type": "reference",
            "options": {"collection": "authors", "idScheme": "framework"}
        }));
        let collection = Collection {
            name: "authors".into(),
            path: "src/content/authors".into(),
            ..Collection::default()
        };
        let mut slugged = file("Grace Hopper.md", None);
        slugged.frontmatter = Some([("slug".to_string(), "grace".to_string())].into());
        let files = [file("Ada Lovelace.md", None), slugged];
        let options = reference_options(
            &files,
            &reference,
            Some(&collection),
            "/site",
            Some(&PATH_ENTRY_IDS),
        );
        let values: Vec<_> = options.iter().map(|option| option.value.as_str()).collect();
        assert_eq!(values, ["ada-lovelace", "grace"]);
    }

    #[test]
    fn controlled_templates_feed_one_another() {
        let mut doc = YamlDoc::parse("title: Hello World\n");
        let schema = |template: &str| FieldTemplateSchema {
            template: Some(template.into()),
            edit_behavior: TemplateEditBehavior::Controlled,
            rows: None,
        };
        let entry = Collection {
            field_schemas: Some(vec![
                ("permalink".into(), schema("/{fields.slug}")),
                ("slug".into(), schema("{fields.title|slug}")),
            ]),
            ..Collection::default()
        };
        apply_controlled_templates(&mut doc, Some(&entry));
        assert_eq!(
            plain_values(&doc),
            *json!({"title": "Hello World", "slug": "hello-world", "permalink": "/hello-world"})
                .as_object()
                .expect("object")
        );
    }
}
