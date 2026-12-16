//! A component's props as the fields of a form, and back. Ported from
//! `PropsForm`, `RawInlineView` and `SlotChildrenFields` in `MdxNodes.tsx`.
//!
//! Props the component's schema declares, and whose value suits the field,
//! are edited as that field. Anything else is edited as the source text
//! between the quotes or braces, so nothing is lost by opening a card.

use posto_core::mdx::{
    assemble_slot_children, js_value_prop, prop_js_value, serialize_jsx, split_slots, value_fits,
    JsValue, MdxProp, MdxPropKind, PropValue,
};
use posto_core::project::adapter::ComponentFields;
use posto_core::{Field, Label};
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Field,
    /// Source text. Quoted when the prop is (or would be) a plain string.
    Raw {
        quoted: bool,
    },
    /// `{...rest}`, shown but not edited.
    Spread,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PropRow {
    /// The field to draw. Its name is the prop's, except for a spread.
    pub field: Field,
    kind: Kind,
    /// The type the component declares, for a prop without its own control.
    pub declared: Option<String>,
}

impl PropRow {
    /// The row holds a JavaScript expression rather than text.
    pub fn is_expression(&self) -> bool {
        matches!(self.kind, Kind::Raw { quoted: false })
    }

    pub fn is_read_only(&self) -> bool {
        self.kind == Kind::Spread
    }
}

fn text_field(name: &str, label: &str) -> Field {
    Field {
        name: name.to_string(),
        kind: "string".to_string(),
        label: Some(Label::Text(label.to_string())),
        ..Field::default()
    }
}

fn find<'a>(props: &'a [MdxProp], name: &str) -> Option<&'a MdxProp> {
    props
        .iter()
        .find(|prop| prop.kind != MdxPropKind::Spread && prop.name == name)
}

fn is_quoted(prop: Option<&MdxProp>, declared: Option<&str>) -> bool {
    match prop {
        Some(prop) => prop.kind == MdxPropKind::String,
        None => {
            declared.is_some_and(|kind| kind.split_whitespace().collect::<String>() == "string")
        }
    }
}

/// The rows for a component's props: the declared ones in the component's
/// order, then the rest in the order they're written.
pub fn prop_rows(schema: Option<&ComponentFields>, props: &[MdxProp]) -> Vec<PropRow> {
    let declared = schema.map_or(&[][..], |schema| &schema.fields);
    let option = |field: &Field, name: &str| {
        let value = field.options.as_ref()?.get(name)?;
        value.as_str().map(str::to_string)
    };
    let mut rows = Vec::new();
    for field in declared {
        let raw_type = option(field, "mdxRawType");
        let prop = find(props, &field.name);
        let fits = match prop.map(prop_js_value) {
            None => true,
            Some(PropValue::Unparsed) => false,
            Some(PropValue::Value(value)) => value_fits(field, &value),
        };
        rows.push(if raw_type.is_none() && fits {
            PropRow {
                field: field.clone(),
                kind: Kind::Field,
                declared: None,
            }
        } else {
            let declared = option(field, "mdxDeclaredType").or(raw_type);
            let quoted = is_quoted(prop, declared.as_deref());
            let field = text_field(&field.name, &field.name);
            PropRow {
                field,
                kind: Kind::Raw { quoted },
                declared,
            }
        });
    }
    for (index, prop) in props.iter().enumerate() {
        if prop.kind == MdxPropKind::Spread {
            let field = text_field(&format!("spread-{index}"), "(spread)");
            rows.push(PropRow {
                field,
                kind: Kind::Spread,
                declared: None,
            });
        } else if !declared.iter().any(|field| field.name == prop.name) {
            let kind = Kind::Raw {
                quoted: is_quoted(Some(prop), None),
            };
            rows.push(PropRow {
                field: text_field(&prop.name, &prop.name),
                kind,
                declared: None,
            });
        }
    }
    rows
}

/// What the rows' fields show.
pub fn prop_values(rows: &[PropRow], props: &[MdxProp]) -> Map<String, Value> {
    let mut values = Map::new();
    for row in rows {
        let name = &row.field.name;
        let value = match row.kind {
            Kind::Field => find(props, name).and_then(|prop| match prop_js_value(prop) {
                PropValue::Value(value) => value.to_json(),
                PropValue::Unparsed => None,
            }),
            Kind::Raw { .. } => find(props, name).map(|prop| prop.value.clone().into()),
            Kind::Spread => name
                .strip_prefix("spread-")
                .and_then(|index| props.get(index.parse::<usize>().ok()?))
                .map(|prop| format!("{{{}}}", prop.value).into()),
        };
        if let Some(value) = value {
            values.insert(name.clone(), value);
        }
    }
    values
}

/// The props once the form's values went from `before` to `after`. Props
/// that weren't edited keep their source exactly.
pub fn edited_props(
    rows: &[PropRow],
    props: &[MdxProp],
    before: &Map<String, Value>,
    after: &Map<String, Value>,
) -> Vec<MdxProp> {
    let mut edited = props.to_vec();
    for row in rows {
        let name = row.field.name.as_str();
        let value = after.get(name);
        if value == before.get(name) {
            continue;
        }
        let next = match row.kind {
            Kind::Spread => continue,
            Kind::Field => {
                let value = value.map_or(JsValue::Undefined, JsValue::from_json);
                js_value_prop(name, &value, row.field.required == Some(true))
            }
            Kind::Raw { quoted } => {
                let value = value
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let kind = match find(&edited, name).map(|prop| prop.kind) {
                    // `<Card wide />` edited to anything else needs the braces.
                    Some(MdxPropKind::Boolean) if value != "true" => MdxPropKind::Expression,
                    Some(kind) => kind,
                    None if quoted => MdxPropKind::String,
                    None => MdxPropKind::Expression,
                };
                Some(MdxProp {
                    name: name.to_string(),
                    value,
                    kind,
                })
            }
        };
        let index = edited
            .iter()
            .position(|prop| prop.kind != MdxPropKind::Spread && prop.name == name);
        match (index, next) {
            (Some(index), Some(next)) => edited[index] = next,
            (Some(index), None) => {
                edited.remove(index);
            }
            (None, Some(next)) => edited.push(next),
            (None, None) => {}
        }
    }
    edited
}

/// The source of an inline component after its props or children changed.
/// `props` is `None` when they couldn't be parsed, which keeps
/// `props_source` as it was.
pub fn inline_source(
    name: &str,
    props: Option<&[MdxProp]>,
    props_source: &str,
    children: Option<&str>,
) -> String {
    match (props, children) {
        (Some(props), children) => serialize_jsx(name, props, children),
        (None, None) => format!("<{name}{props_source}/>"),
        (None, Some(children)) => format!("<{name}{props_source}>{children}</{name}>"),
    }
}

/// An inline component's children as text: `None` names the default slot.
pub type SlotText = (Option<String>, String);

/// One text per slot that the component declares or the children use. The
/// default slot is left out when the component has none and it's empty.
pub fn slot_texts(schema: Option<&ComponentFields>, children: Option<&str>) -> Vec<SlotText> {
    let buckets = split_slots(children);
    let mut slots: Vec<SlotText> = Vec::new();
    let has_default = schema.is_none_or(|schema| schema.has_default_slot == Some(true));
    if has_default || !buckets.default_content.trim().is_empty() {
        slots.push((None, buckets.default_content));
    }
    for slot in buckets.named {
        let text = slot
            .pieces
            .iter()
            .map(|piece| piece.text.as_str())
            .collect();
        slots.push((Some(slot.name), text));
    }
    for declared in schema
        .iter()
        .flat_map(|schema| schema.slots.iter().flatten())
    {
        if !slots
            .iter()
            .any(|(name, _)| name.as_ref() == Some(declared))
        {
            slots.push((Some(declared.clone()), String::new()));
        }
    }
    slots
}

/// The children source for edited slot texts.
pub fn children_source(slots: &[SlotText]) -> Option<String> {
    let default = slots.iter().find(|(name, _)| name.is_none());
    let named: Vec<(String, String)> = slots
        .iter()
        .filter_map(|(name, text)| Some((name.clone()?, text.clone())))
        .collect();
    assemble_slot_children(default.map_or("", |(_, text)| text), &named)
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_core::mdx::parse_props;
    use serde_json::json;

    fn schema() -> ComponentFields {
        serde_json::from_value(json!({
            "fields": [
                {"name": "title", "type": "string", "required": true},
                {"name": "count", "type": "number"},
                {"name": "onClick", "type": "string", "options": {"mdxRawType": "() => void"}}
            ],
            "diagnostics": [],
            "slots": ["footer"],
            "hasDefaultSlot": false
        }))
        .expect("schema")
    }

    fn edit(source: &str, name: &str, value: Option<Value>) -> String {
        let props = parse_props(source).expect("props");
        let rows = prop_rows(Some(&schema()), &props);
        let before = prop_values(&rows, &props);
        let mut after = before.clone();
        match value {
            Some(value) => after.insert(name.into(), value),
            None => after.remove(name),
        };
        let props = edited_props(&rows, &props, &before, &after);
        inline_source("Card", Some(&props), "", None)
    }

    #[test]
    fn declared_props_come_first_and_spreads_stay() {
        let props = parse_props(r#" extra={1 + 1} {...rest} title="Hi""#).expect("props");
        let rows = prop_rows(Some(&schema()), &props);
        let names: Vec<_> = rows.iter().map(|row| row.field.name.as_str()).collect();
        assert_eq!(names, ["title", "count", "onClick", "extra", "spread-1"]);
        assert!(rows[2].is_expression() && rows[3].is_expression());
        assert_eq!(rows[2].declared.as_deref(), Some("() => void"));
        assert!(rows[4].is_read_only());
        let values = prop_values(&rows, &props);
        assert_eq!(
            Value::Object(values),
            json!({"title": "Hi", "extra": "1 + 1", "spread-1": "{...rest}"})
        );
    }

    #[test]
    fn edits_leave_the_other_props_as_written() {
        let source = r#" title="Hi" extra={ a ?? b } {...rest}"#;
        assert_eq!(
            edit(source, "count", Some(json!(3))),
            r#"<Card title="Hi" extra={ a ?? b } {...rest} count={3} />"#
        );
        assert_eq!(
            edit(source, "title", None),
            r#"<Card extra={ a ?? b } {...rest} />"#
        );
    }

    #[test]
    fn a_value_the_field_cannot_show_is_edited_as_source() {
        assert_eq!(
            edit(
                " count={items.length}",
                "count",
                Some(json!("items.length + 1"))
            ),
            "<Card count={items.length + 1} />"
        );
        assert_eq!(
            edit(" wide", "wide", Some(json!("false"))),
            "<Card wide={false} />"
        );
    }

    #[test]
    fn slots_round_trip() {
        let children = "Text <Fragment slot=\"footer\">Bye</Fragment>";
        let mut slots = slot_texts(Some(&schema()), Some(children));
        assert_eq!(slots.len(), 2);
        slots[1].1 = "See you".into();
        let source = children_source(&slots).expect("children");
        assert!(
            source.contains("Text") && source.contains("See you"),
            "{source}"
        );
        assert_eq!(
            slot_texts(Some(&schema()), None),
            [(Some("footer".into()), String::new())]
        );
        assert_eq!(slot_texts(None, None), [(None, String::new())]);
    }
}
