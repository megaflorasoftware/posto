//! Form helpers shared by the frontmatter form, the data-entry form and the
//! new-entry draft. Ported from `formModel.ts`.

use crate::form::require_value;
use posto_core::document::{DocumentFormat, EditableDoc, SetOptions};
use posto_core::js::scalar_string;
use posto_core::project::entry_ids::EntryIdSource;
use posto_core::schema::field_applies;
use posto_core::schema::filename::expand_field_template;
use posto_core::schema::matching::path_in_collection;
use posto_core::schema::names::names_in_key;
use posto_core::schema::values::{empty_value, new_object};
use posto_core::yaml::js_value;
use posto_core::{Collection, Field, FileEntry, IdScheme, PathSegment, TemplateEditBehavior};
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

/// A new value as a document in this format can say it: TOML has no `null`.
pub(crate) fn writable(field: &Field, value: &Value, format: DocumentFormat) -> Option<Value> {
    if value.is_null() && format == DocumentFormat::Toml {
        let mut field = field.clone();
        require_value(&mut field);
        return empty_value(&field);
    }
    Some(value.clone())
}

/// The object at `base`, as plain values; empty when there is none.
pub(crate) fn values_at(doc: &EditableDoc, base: &[PathSegment]) -> Map<String, Value> {
    if base.is_empty() {
        return doc.plain_values();
    }
    match doc.get(base) {
        Some(Value::Object(values)) => values,
        _ => Map::new(),
    }
}

/// Writes `null` for the keys Astro requires but lets be empty, where an
/// object there is lacks them. Without them the site doesn't build, and there
/// is nothing for the user to decide. Defaults aren't written.
pub(crate) fn write_nulls(doc: &mut EditableDoc, fields: &[Field], base: &[PathSegment]) {
    let record = values_at(doc, base);
    for field in fields.iter().filter(|field| field.name != "body") {
        let mut path = base.to_vec();
        path.push(PathSegment::Key(field.name.clone()));
        match record.get(&field.name) {
            None if field.options.empty_as_null == Some(true) && field_applies(field, &record) => {
                doc.set(&path, &Value::Null, SetOptions::default());
            }
            Some(Value::Object(_)) if field.kind == "object" => {
                write_nulls(doc, field.fields.as_deref().unwrap_or_default(), &path);
            }
            _ => {}
        }
    }
}

/// Fields whose value a collection template controls, in `.posto` order.
fn controlled_templates(entry: Option<&Collection>) -> Vec<(Vec<PathSegment>, &str)> {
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
            let names = names_in_key(name).into_iter();
            Some((names.map(PathSegment::Key).collect(), template))
        })
        .collect()
}

/// Whether everything around the value at `path` is an object, or isn't there
/// yet. A template in a list has no item to fill.
fn is_in_objects(doc: &EditableDoc, base: &[PathSegment], path: &[PathSegment]) -> bool {
    (1..path.len()).all(|end| {
        let parent = doc.get(&[base, &path[..end]].concat());
        matches!(parent, None | Some(Value::Null | Value::Object(_)))
    })
}

/// Recomputes every controlled field of the entry at `base` after an edit.
/// Repeated passes let controlled fields feed one another.
pub fn apply_controlled_templates(
    doc: &mut EditableDoc,
    base: &[PathSegment],
    entry: Option<&Collection>,
) {
    let controlled = controlled_templates(entry);
    for _ in 0..=controlled.len() {
        let mut changed = false;
        for (name, template) in &controlled {
            let Some(expanded) = expand_field_template(template, &values_at(doc, base)) else {
                continue;
            };
            if !is_in_objects(doc, base, name) {
                continue;
            }
            let path = [base, name].concat();
            let expanded = Value::String(expanded);
            if doc.get(&path).as_ref() == Some(&expanded) {
                continue;
            }
            doc.set(&path, &expanded, SetOptions::default());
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

/// The value a newly added list item starts with. `None` when it has to come
/// from the user, as text or a number does.
pub fn new_item_value(field: &Field) -> Option<Value> {
    if field.kind == "object" {
        // Built as a JavaScript object, so index-like keys come first.
        return Some(js_value(&Value::Object(new_object(field))));
    }
    if field.kind == "boolean" {
        return Some(Value::Bool(false));
    }
    // A list's default is the whole list, not an item.
    present(field.default.as_ref())
        .filter(|default| !default.is_array())
        .cloned()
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
    // An entry that is a folder can be listed by that name.
    let name = match file.data_entry {
        Some(_) => file.name.as_str(),
        None => file.path.rsplit('/').next().unwrap_or(&file.path),
    };
    let dot = name.rfind('.').filter(|dot| *dot > 0);
    let bare = dot.map_or(name, |dot| &name[..dot]);
    TOKEN
        .replace_all(template, |captures: &Captures| match &captures[1] {
            "name" => name.to_string(),
            "path" => root_relative(root, &file.path),
            "filename" => bare.to_string(),
            "extension" => dot.map_or(String::new(), |dot| name[dot + 1..].to_string()),
            "primary" => file.title.clone().unwrap_or_else(|| bare.to_string()),
            _ => String::new(),
        })
        .into_owned()
}

/// Whether a field that stores `template`, or else the entry's ID, can refer to
/// the entries of a list without IDs. Their place, which is all the name they
/// have, is another's once the list changes.
pub(crate) fn can_name_positional(template: Option<&String>) -> bool {
    template.is_some_and(|template| template.contains("{primary}") && !template.contains("name}"))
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
        (Some(IdScheme::Framework), Some(ids), Some(collection)) => Some((ids, collection)),
        _ => None,
    };
    let mut seen = HashSet::new();
    let mut options = Vec::new();
    let names_positional = can_name_positional(field.options.value.as_ref());
    for file in files {
        let entry = file.data_entry.as_ref();
        if entry.is_some_and(|entry| entry.identity.is_positional()) && !names_positional {
            continue;
        }
        let value = match (&framework, &field.options.value, &file.data_entry) {
            (None, Some(template), _) => reference_template(template, root, file),
            // Its path is the whole document's.
            (_, _, Some(entry)) => entry.id.clone(),
            (Some((ids, collection)), _, None) => {
                let slug = file
                    .frontmatter
                    .as_ref()
                    .and_then(|frontmatter| frontmatter.get("slug"))
                    .map(String::as_str);
                let path = path_in_collection(collection, root, &file.path);
                ids.derive(path.unwrap_or(&file.path), slug)
            }
            (None, None, None) => root_relative(root, &file.path),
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
    fn new_items_start_with_defaults_and_what_is_required() {
        let list = field(json!({
            "name": "links", "type": "object", "list": true,
            "fields": [
                {"name": "label", "type": "string"},
                {"name": "kind", "type": "string", "default": "web"},
                {"name": "meta", "type": "object", "fields": [{"name": "rel", "type": "string"}]},
                {"name": "none", "type": "string", "default": null},
                {"name": "name", "type": "string", "required": true},
                {"name": "weight", "type": "number", "required": true},
                {"name": "seo", "type": "object", "required": true, "fields": [
                    {"name": "title", "type": "string", "required": true},
                    {"name": "index", "type": "boolean", "required": true},
                    {"name": "note", "type": "string"}
                ]}
            ]
        }));
        assert_eq!(
            new_item_value(&list),
            Some(json!({"kind": "web", "name": "", "seo": {"title": "", "index": false}}))
        );
        let item = |value: Value| new_item_value(&field(value));
        assert_eq!(item(json!({"name": "tags", "type": "string"})), None);
        assert_eq!(item(json!({"name": "days", "type": "date"})), None);
        assert_eq!(
            item(json!({"name": "tags", "type": "string", "list": true, "default": []})),
            None
        );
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
        let mut doc = EditableDoc::parse(
            "title: Hello World\n",
            posto_core::document::DocumentFormat::Yaml,
        );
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
        apply_controlled_templates(&mut doc, &[], Some(&entry));
        assert_eq!(
            doc.plain_values(),
            *json!({"title": "Hello World", "slug": "hello-world", "permalink": "/hello-world"})
                .as_object()
                .expect("object")
        );
    }

    /// The key of a schema says whether a dot is part of a name.
    #[test]
    fn controlled_templates_fill_the_field_they_are_for() {
        let filled = |key: &str, source: &str| {
            let mut doc = EditableDoc::parse(source, DocumentFormat::Yaml);
            let schema = FieldTemplateSchema {
                template: Some("{fields.title}".into()),
                edit_behavior: TemplateEditBehavior::Controlled,
                rows: None,
            };
            let entry = Collection {
                field_schemas: Some(vec![(key.into(), schema)]),
                ..Collection::default()
            };
            apply_controlled_templates(&mut doc, &[], Some(&entry));
            doc.source().to_string()
        };
        let title = "title: Hi\n";
        assert_eq!(
            filled(r"seo\.title", title),
            "title: Hi\nseo.title: \"Hi\"\n"
        );
        assert_eq!(
            filled("seo.title", title),
            "title: Hi\nseo:\n  title: \"Hi\"\n"
        );
        // There's no one item for it in a list, nor a place in text.
        for kept in ["title: Hi\nseo:\n  - title: x\n", "title: Hi\nseo: text\n"] {
            assert_eq!(filled("seo.title", kept), kept);
        }
    }
}
