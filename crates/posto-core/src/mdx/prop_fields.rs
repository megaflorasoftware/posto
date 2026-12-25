//! Bridges Astro `Props` declarations and MDX prop attributes to the schema
//! field model, so component cards render the same controls as the frontmatter
//! form. Types that don't map to a form control (functions, tuples, types that
//! weren't found, …) return `None` and fall back to a text or expression input.

use super::component_types::{ContentType, PropDef, PropType};
use super::mdx::{MdxProp, MdxPropKind};
use crate::js::ast::parse_literal;
use crate::js::{number_string, JsValue};
use crate::types::{
    Collection, CollectionSchema, EntryType, Field, FieldOptions, IdScheme, ListOption,
    MediaLibrary,
};
use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AstroPropTypeContext {
    /// Every collection with a schema. Collection-aware Astro utility types resolve against these.
    pub collections: Vec<CollectionSchema>,
    /// File-backed collections that can power reference pickers.
    pub editable_collections: Option<Vec<Collection>>,
    /// Collections discovered as managed image libraries.
    pub media_libraries: Option<Vec<MediaLibrary>>,
}

fn collection_schema<'a>(
    context: Option<&'a AstroPropTypeContext>,
    collection: &str,
) -> Option<&'a CollectionSchema> {
    context?
        .collections
        .iter()
        .find(|entry| entry.name == collection)
}

fn editable_collection<'a>(
    context: Option<&'a AstroPropTypeContext>,
    collection: &str,
) -> Option<&'a Collection> {
    context?
        .editable_collections
        .as_ref()?
        .iter()
        .find(|entry| entry.kind == EntryType::Collection && entry.name == collection)
        // Without knowing where its files are, there are none to pick from.
        .filter(|entry| entry.unresolved != Some(true))
}

fn clone_field(field: &Field, name: &str) -> Field {
    Field {
        name: name.to_string(),
        ..field.clone()
    }
}

fn simple_field(name: &str, kind: &str) -> Field {
    Field {
        name: name.to_string(),
        kind: kind.to_string(),
        ..Field::default()
    }
}

fn field_with_options(name: &str, kind: &str, options: FieldOptions) -> Field {
    Field {
        options,
        ..simple_field(name, kind)
    }
}

fn select_field(name: &str, values: Vec<String>) -> Field {
    let options = FieldOptions {
        values: Some(values.into_iter().map(Value::String).collect()),
        ..FieldOptions::default()
    };
    field_with_options(name, "select", options)
}

fn collection_data_field(
    name: &str,
    collection: &CollectionSchema,
    path: &[String],
) -> Option<Field> {
    if path.is_empty() {
        return Some(Field {
            fields: Some(
                collection
                    .fields
                    .iter()
                    .filter(|field| field.name != "body")
                    .cloned()
                    .collect(),
            ),
            ..simple_field(name, "object")
        });
    }
    let mut fields: &[Field] = &collection.fields;
    let mut selected: Option<&Field> = None;
    for segment in path {
        let found = fields.iter().find(|field| &field.name == segment)?;
        selected = Some(found);
        fields = found.fields.as_deref().unwrap_or(&[]);
    }
    selected.map(|field| clone_field(field, name))
}

/// Maps Astro's generated content utility types to values the MDX author can
/// safely serialize. Full CollectionEntry/SchemaContext values remain raw
/// expressions: they are runtime objects and must not be fabricated as JSON.
fn content_field(
    name: &str,
    kind: &ContentType,
    context: Option<&AstroPropTypeContext>,
) -> Option<Field> {
    let (collection_name, path) = match kind {
        ContentType::CollectionKey => {
            let names = context?.collections.iter().map(|c| c.name.clone());
            let names: Vec<String> = names.collect();
            return (!names.is_empty()).then(|| select_field(name, names));
        }
        ContentType::SchemaContext => return None,
        ContentType::Entry { collection, path } => (collection.as_str(), path),
    };
    let collection = collection_schema(context, collection_name);
    let editable = editable_collection(context, collection_name);
    // A complete entry includes compiled/runtime-only properties. It is valid
    // as a prop type, but can only be authored as an expression such as `{post}`.
    let (property, data_path) = path.split_first()?;
    match property.as_str() {
        "id" => {
            collection?;
            let is_library = context
                .and_then(|context| context.media_libraries.as_ref())
                .is_some_and(|libraries| {
                    libraries
                        .iter()
                        .any(|library| library.collection == collection_name)
                });
            let derivable = editable.is_some_and(|entry| entry.opaque_entry_ids != Some(true));
            if is_library || derivable {
                let options = FieldOptions {
                    collection: Some(collection_name.into()),
                    id_scheme: Some(IdScheme::Framework),
                    ..FieldOptions::default()
                };
                Some(field_with_options(name, "reference", options))
            } else {
                Some(simple_field(name, "string"))
            }
        }
        "filePath" => {
            if editable.is_some() {
                let options = FieldOptions {
                    collection: Some(collection_name.into()),
                    ..FieldOptions::default()
                };
                Some(field_with_options(name, "reference", options))
            } else {
                collection.map(|_| simple_field(name, "string"))
            }
        }
        "collection" => Some(select_field(name, vec![collection_name.to_string()])),
        "data" => collection.and_then(|c| collection_data_field(name, c, data_path)),
        "body" => data_path.is_empty().then(|| simple_field(name, "text")),
        // RenderedContent is loader/compiler output, not authorable source data.
        _ => None,
    }
}

fn type_field(
    name: &str,
    kind: &PropType,
    context: Option<&AstroPropTypeContext>,
) -> Option<Field> {
    match kind {
        PropType::String => Some(simple_field(name, "string")),
        PropType::Number => Some(simple_field(name, "number")),
        PropType::Boolean => Some(simple_field(name, "boolean")),
        PropType::Literal(JsValue::String(text)) => Some(select_field(name, vec![text.clone()])),
        PropType::Union(members) => {
            let members: Vec<&PropType> = members
                .iter()
                .filter(|member| **member != PropType::Nullish)
                .collect();
            match members.as_slice() {
                [] => return None,
                [single] => return type_field(name, single, context),
                _ => {}
            }
            let literals = members.into_iter().map(|member| match member {
                PropType::Literal(JsValue::String(text)) => Some(text.clone()),
                _ => None,
            });
            let literals: Vec<String> = literals.collect::<Option<_>>()?;
            Some(select_field(name, literals))
        }
        PropType::Array(item) => {
            let item = type_field(name, item, context)?;
            // Nested arrays have no control.
            (!item.is_list()).then(|| Field {
                list: Some(ListOption::Enabled(true)),
                ..item
            })
        }
        PropType::Content(content) => content_field(name, content, context),
        PropType::Object(members) if !members.is_empty() => {
            // Any unmappable member sends the whole prop to raw expression
            // editing; a partial form would drop the members it can't render.
            let children = members
                .iter()
                .map(|member| astro_prop_field(member, context));
            Some(Field {
                fields: Some(children.collect::<Option<_>>()?),
                ..simple_field(name, "object")
            })
        }
        _ => None,
    }
}

/// Form field for a declared Astro prop, or `None` when the type has no
/// matching control and the prop should edit as text or a raw expression.
pub fn astro_prop_field(prop: &PropDef, context: Option<&AstroPropTypeContext>) -> Option<Field> {
    let mut field = type_field(&prop.name, &prop.kind, context)?;
    if !prop.optional {
        field.required = Some(true);
    }
    Some(field)
}

/// The props that `CollectionEntry<'posts'>['data']` stands for.
pub fn content_data_fields(
    data: &ContentType,
    context: Option<&AstroPropTypeContext>,
) -> Vec<Field> {
    content_field("Props", data, context)
        .filter(|field| field.kind == "object")
        .and_then(|field| field.fields)
        .unwrap_or_default()
}

/// What a prop carries: a plain value, or `Unparsed` (the TypeScript's
/// `UNPARSED` symbol) for dynamic expressions that aren't literal data.
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    Unparsed,
    Value(JsValue),
}

/// JS value carried by a prop: strings verbatim, shorthand booleans as true,
/// literal expressions parsed into plain data. Anything dynamic comes back as
/// `Unparsed`.
pub fn prop_js_value(prop: &MdxProp) -> PropValue {
    match prop.kind {
        MdxPropKind::String => PropValue::Value(JsValue::String(prop.value.clone())),
        MdxPropKind::Boolean => PropValue::Value(JsValue::Bool(true)),
        MdxPropKind::Spread => PropValue::Unparsed,
        MdxPropKind::Expression => {
            parse_literal(&prop.value).map_or(PropValue::Unparsed, PropValue::Value)
        }
    }
}

/// Prop attribute for an edited JS value; `None` removes the prop. `false` and
/// an empty list remove it too, as leaving a prop out usually means the same.
/// `explicit` writes them out: for a required prop, or one whose default is
/// something else.
pub fn js_value_prop(name: &str, value: &JsValue, explicit: bool) -> Option<MdxProp> {
    let prop = |value: String, kind| MdxProp {
        name: name.to_string(),
        value,
        kind,
    };
    match value {
        JsValue::Undefined | JsValue::Null => None,
        JsValue::String(s) if s.is_empty() => None,
        JsValue::Bool(true) => Some(prop("true".into(), MdxPropKind::Boolean)),
        JsValue::Bool(false) if explicit => Some(prop("false".into(), MdxPropKind::Expression)),
        JsValue::Bool(false) => None,
        // A quoted attribute would run into the indentation of the lines
        // around it, or be cut in two by a blank one.
        JsValue::String(s) if s.contains(['\n', '\r']) => Some(prop(
            value.stringify().unwrap_or_default(),
            MdxPropKind::Expression,
        )),
        JsValue::String(s) => Some(prop(s.clone(), MdxPropKind::String)),
        JsValue::Number(n) => Some(prop(number_string(*n), MdxPropKind::Expression)),
        JsValue::Array(items) if items.is_empty() && !explicit => None,
        JsValue::Array(_) | JsValue::Object(_) => Some(prop(
            value.stringify().unwrap_or_default(),
            MdxPropKind::Expression,
        )),
    }
}

fn scalar_fits(field: &Field, value: &JsValue) -> bool {
    // Empty slots fit anything: absent members, and the "" placeholders the
    // form's add-item flow writes for every new list entry.
    match value {
        JsValue::Undefined | JsValue::Null => return true,
        JsValue::String(s) if s.is_empty() => return true,
        _ => {}
    }
    match field.kind.as_str() {
        "string" | "select" | "reference" => matches!(value, JsValue::String(_)),
        "number" => matches!(value, JsValue::Number(_)),
        "boolean" => matches!(value, JsValue::Bool(_)),
        "object" => {
            let JsValue::Object(_) = value else {
                return false;
            };
            field
                .fields
                .iter()
                .flatten()
                .all(|child| value_fits(child, value.get(&child.name)))
        }
        _ => true,
    }
}

/// True when a parsed prop value is shaped for the field's control, so the
/// form can edit it without mangling (mismatches keep the expression input).
pub fn value_fits(field: &Field, value: &JsValue) -> bool {
    if matches!(value, JsValue::Undefined) {
        return true;
    }
    if field.is_list() {
        return match value {
            JsValue::Array(items) => items.iter().all(|item| scalar_fits(field, item)),
            _ => false,
        };
    }
    scalar_fits(field, value)
}
