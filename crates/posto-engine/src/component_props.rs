//! A component's props as the fields of a form, and back. Ported from
//! `PropsForm`, `RawInlineView` and `SlotChildrenFields` in `MdxNodes.tsx`.
//!
//! Props the component's schema declares, and whose value suits the field,
//! are edited as that field. Anything else is edited as the source text
//! between the quotes or braces, so nothing is lost by opening a card. An
//! expression is only written while it is one: a half-typed one would stop the
//! page from building.

use posto_core::js::ast::is_expression;
use posto_core::mdx::{
    assemble_slot_children, js_value_prop, prop_js_value, serialize_jsx, split_slots, value_fits,
    JsValue, MdxProp, MdxPropKind, PropValue,
};
use posto_core::project::adapter::ComponentFields;
use posto_core::shortcodes::{position, write_shortcode, TagForm};
use posto_core::{Field, Label};
use serde_json::{Map, Value};

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Field,
    /// Source text. Quoted when the prop is (or would be) a plain string.
    Raw {
        quoted: bool,
    },
    /// A shortcode's number or word without quotes. It gets them if it needs to.
    Bare,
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

/// The name of the row for what's between a shortcode's tags when that isn't
/// Markdown. No parameter can have it.
const CONTENT: &str = "(content)";

/// A shortcode's props, with its content among them for the form to edit.
pub fn with_content(props: &[MdxProp], content: Option<&str>) -> Vec<MdxProp> {
    let content = content.map(|content| MdxProp {
        name: CONTENT.to_string(),
        value: content.trim_matches('\n').to_string(),
        kind: MdxPropKind::String,
    });
    props.iter().cloned().chain(content).collect()
}

/// The props without the content, and that in lines of its own if it was.
pub fn split_content(props: &[MdxProp], before: Option<&str>) -> (Vec<MdxProp>, Option<String>) {
    let (content, props): (Vec<_>, Vec<_>) =
        props.iter().cloned().partition(|prop| prop.name == CONTENT);
    let content = before.map(|before| {
        let text = content.first().map_or("", |prop| prop.value.as_str());
        let inline = !before.is_empty() && !before.contains('\n') && !text.contains('\n');
        match text.is_empty() || inline {
            true => text.to_string(),
            false => format!("\n{text}\n"),
        }
    });
    (props, content)
}

/// What a prop has in it. A word without quotes is text in Hugo.
fn value_of(prop: &MdxProp, form: TagForm) -> PropValue {
    match prop_js_value(prop) {
        PropValue::Unparsed if matches!(form, TagForm::Angle | TagForm::Percent) => {
            PropValue::Value(JsValue::String(prop.value.clone()))
        }
        value => value,
    }
}

/// [`js_value_prop`] for a tag that takes text, numbers and booleans.
fn shortcode_prop(name: &str, value: &JsValue, explicit: bool) -> Option<MdxProp> {
    match value {
        JsValue::String(text) if text.contains('\n') => Some(MdxProp {
            name: name.to_string(),
            value: text.clone(),
            kind: MdxPropKind::String,
        }),
        value => js_value_prop(name, value, explicit),
    }
}

/// The text of a prop that is a string however it's written, as in
/// `title={"It's 6\" tall"}`.
fn string_value(prop: &MdxProp) -> Option<String> {
    match prop_js_value(prop) {
        PropValue::Value(JsValue::String(text)) => Some(text),
        _ => None,
    }
}

/// The boolean a prop has when it isn't passed.
fn boolean_default(field: &Field) -> Option<bool> {
    let is_boolean = field.kind == "boolean" && !field.is_list();
    field.default.as_ref().filter(|_| is_boolean)?.as_bool()
}

/// The rows for a component's props: the declared ones in the component's
/// order, then the rest in the order they're written.
pub fn prop_rows(
    schema: Option<&ComponentFields>,
    props: &[MdxProp],
    form: TagForm,
) -> Vec<PropRow> {
    let declared = schema.map_or(&[][..], |schema| &schema.fields);
    // A shortcode is given all of its parameters by name or none of them.
    let is_named = |name: &str| position(name).is_none();
    let given = props.iter().find(|prop| prop.name != CONTENT);
    let has_names = declared.iter().any(|field| is_named(&field.name));
    let named = given.map_or(has_names, |prop| is_named(&prop.name));
    let takes = |name: &str| form == TagForm::Jsx || is_named(name) == named;
    let raw_kind = |quoted: bool| match form {
        TagForm::Jsx => Kind::Raw { quoted },
        _ if quoted => Kind::Raw { quoted },
        _ => Kind::Bare,
    };
    let mut rows = Vec::new();
    for field in declared.iter().filter(|field| takes(&field.name)) {
        let raw_type = field.options.mdx_raw_type.clone();
        let prop = find(props, &field.name);
        let fits = match prop.map(|prop| value_of(prop, form)) {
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
            let declared = field.options.mdx_declared_type.clone().or(raw_type);
            let text = field.options.mdx_text == Some(true);
            let quoted = match prop {
                Some(prop) if text => string_value(prop).is_some(),
                Some(prop) => prop.kind == MdxPropKind::String,
                None => text,
            };
            let field = Field {
                label: field.label.clone().filter(|_| form != TagForm::Jsx),
                ..text_field(&field.name, &field.name)
            };
            PropRow {
                field,
                kind: raw_kind(quoted),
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
        } else if prop.name == CONTENT {
            let mut field = text_field(CONTENT, "Content");
            field.kind = "text".into();
            rows.push(PropRow {
                field,
                kind: Kind::Raw { quoted: true },
                declared: None,
            });
        } else if !declared.iter().any(|field| field.name == prop.name) {
            let label = match position(&prop.name).filter(|_| form != TagForm::Jsx) {
                Some(at) => format!("Parameter {}", at + 1),
                None => prop.name.clone(),
            };
            rows.push(PropRow {
                field: text_field(&prop.name, &label),
                kind: raw_kind(prop.kind == MdxPropKind::String),
                declared: None,
            });
        }
    }
    rows
}

/// What the rows' fields show.
pub fn prop_values(rows: &[PropRow], props: &[MdxProp], form: TagForm) -> Map<String, Value> {
    let mut values = Map::new();
    for row in rows {
        let name = &row.field.name;
        let value = match row.kind {
            Kind::Field => match find(props, name).map(|prop| value_of(prop, form)) {
                Some(PropValue::Value(value)) => value.to_json(),
                Some(PropValue::Unparsed) => None,
                None => boolean_default(&row.field).map(Value::Bool),
            },
            Kind::Raw { quoted: true } => find(props, name).and_then(string_value).map(Value::from),
            Kind::Raw { quoted: false } | Kind::Bare => {
                find(props, name).map(|prop| prop.value.clone().into())
            }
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
    form: TagForm,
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
                let required = row.field.required == Some(true);
                let default = boolean_default(&row.field);
                if !required && default.is_some() && value.and_then(Value::as_bool) == default {
                    None
                } else {
                    let value = value.map_or(JsValue::Undefined, JsValue::from_json);
                    let explicit = required || row.field.options.mdx_explicit == Some(true);
                    match form {
                        TagForm::Jsx => js_value_prop(name, &value, explicit),
                        _ => shortcode_prop(name, &value, explicit),
                    }
                }
            }
            Kind::Bare => Some(MdxProp {
                name: name.to_string(),
                value: value
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                kind: MdxPropKind::Expression,
            }),
            Kind::Raw { quoted } => {
                let value = value
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let written = find(&edited, name).map(|prop| prop.kind);
                let kind = match written {
                    _ if quoted => MdxPropKind::String,
                    // `<Card wide />` edited to anything else needs the braces.
                    Some(MdxPropKind::Boolean) if value == "true" => MdxPropKind::Boolean,
                    _ => MdxPropKind::Expression,
                };
                let is_empty = value.trim().is_empty();
                if kind == MdxPropKind::Expression && !is_empty && !is_expression(&value) {
                    continue;
                }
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
    form: TagForm,
    props: Option<&[MdxProp]>,
    props_source: &str,
    children: Option<&str>,
) -> String {
    if form != TagForm::Jsx {
        // Inline, each of its tags is on its own.
        return write_shortcode(name, form, props, props_source, false, None);
    }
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
        let rows = prop_rows(Some(&schema()), &props, TagForm::Jsx);
        let before = prop_values(&rows, &props, TagForm::Jsx);
        let mut after = before.clone();
        match value {
            Some(value) => after.insert(name.into(), value),
            None => after.remove(name),
        };
        let props = edited_props(&rows, &props, &before, &after, TagForm::Jsx);
        inline_source("Card", TagForm::Jsx, Some(&props), "", None)
    }

    #[test]
    fn declared_props_come_first_and_spreads_stay() {
        let props = parse_props(r#" extra={1 + 1} {...rest} title="Hi""#).expect("props");
        let rows = prop_rows(Some(&schema()), &props, TagForm::Jsx);
        let names: Vec<_> = rows.iter().map(|row| row.field.name.as_str()).collect();
        assert_eq!(names, ["title", "count", "onClick", "extra", "spread-1"]);
        assert!(rows[2].is_expression() && rows[3].is_expression());
        assert_eq!(rows[2].declared.as_deref(), Some("() => void"));
        assert!(rows[4].is_read_only());
        let values = prop_values(&rows, &props, TagForm::Jsx);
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

    /// Edits one prop of a component whose fields are given as JSON.
    fn edit_field(field: Value, source: &str, value: Option<Value>) -> String {
        let name = field["name"].as_str().expect("a name").to_string();
        let schema = json!({"fields": [field], "diagnostics": []});
        let schema: ComponentFields = serde_json::from_value(schema).expect("schema");
        let props = parse_props(source).expect("props");
        let rows = prop_rows(Some(&schema), &props, TagForm::Jsx);
        let before = prop_values(&rows, &props, TagForm::Jsx);
        let mut after = before.clone();
        match value {
            Some(value) => after.insert(name, value),
            None => after.remove(&name),
        };
        let props = edited_props(&rows, &props, &before, &after, TagForm::Jsx);
        inline_source("Card", TagForm::Jsx, Some(&props), "", None)
    }

    #[test]
    fn a_boolean_is_written_when_it_differs_from_its_default() {
        let on = json!({"name": "open", "type": "boolean", "default": true, "options": {"mdxExplicit": true}});
        let props = parse_props("").expect("props");
        let schema = json!({"fields": [on], "diagnostics": []});
        let schema: ComponentFields = serde_json::from_value(schema).expect("schema");
        let rows = prop_rows(Some(&schema), &props, TagForm::Jsx);
        assert_eq!(
            prop_values(&rows, &props, TagForm::Jsx)["open"],
            json!(true)
        );

        assert_eq!(
            edit_field(on.clone(), "", Some(json!(false))),
            "<Card open={false} />"
        );
        assert_eq!(
            edit_field(on, " open={false}", Some(json!(true))),
            "<Card />"
        );
        let off = json!({"name": "open", "type": "boolean"});
        assert_eq!(
            edit_field(off.clone(), "", Some(json!(true))),
            "<Card open />"
        );
        assert_eq!(edit_field(off, " open", Some(json!(false))), "<Card />");
        // Nothing says what leaving it out means.
        let unknown = json!({"name": "open", "type": "boolean", "options": {"mdxExplicit": true}});
        assert_eq!(
            edit_field(unknown, " open", Some(json!(false))),
            "<Card open={false} />"
        );
    }

    #[test]
    fn text_with_both_quotes_or_lines_is_an_expression() {
        let title = json!({"name": "title", "type": "string"});
        let edit = |text: &str| edit_field(title.clone(), "", Some(json!(text)));
        assert_eq!(edit("It's 6\" tall"), r#"<Card title={"It's 6\" tall"} />"#);
        assert_eq!(edit("6\" tall"), r#"<Card title='6" tall' />"#);
        assert_eq!(edit("a\nb"), r#"<Card title={"a\nb"} />"#);
        assert_eq!(
            edit("It's 6\" &amp; tall"),
            r#"<Card title="It's 6&quot; &amp; tall" />"#
        );
    }

    #[test]
    fn a_type_that_was_not_found_takes_text() {
        let size = json!({"name": "size", "type": "text", "options": {"mdxRawType": "Size", "mdxText": true}});
        let edit = |source: &str, text: &str| edit_field(size.clone(), source, Some(json!(text)));
        assert_eq!(edit("", "sm"), r#"<Card size="sm" />"#);
        assert_eq!(edit(r#" size="sm""#, "lg"), r#"<Card size="lg" />"#);
        assert_eq!(edit(r#" size={"sm"}"#, "lg"), r#"<Card size="lg" />"#);
        // An expression stays one.
        assert_eq!(edit(" size={big}", "small"), "<Card size={small} />");
        let tall = r#" size={"It's 6\" tall"}"#;
        assert_eq!(
            edit(tall, "It's 7\" tall"),
            r#"<Card size={"It's 7\" tall"} />"#
        );
    }

    #[test]
    fn an_expression_is_written_once_it_is_one() {
        let half = |text: &str| edit(" onClick={go}", "onClick", Some(json!(text)));
        for text in [
            "go(",
            "() =>",
            "}",
            "{a: 1",
            "a b",
            "x as string",
            "/* a */",
        ] {
            assert_eq!(half(text), "<Card onClick={go} />", "{text}");
        }
        assert_eq!(half("() => go()"), "<Card onClick={() => go()} />");
        assert_eq!(half("{a: 1}"), "<Card onClick={{a: 1}} />");
        assert_eq!(half(""), "<Card />");
    }

    fn shortcode_schema() -> ComponentFields {
        serde_json::from_value(json!({
            "fields": [
                {"name": "src", "type": "string"},
                {"name": "width", "type": "number"},
                {"name": "lazy", "type": "boolean", "default": true, "options": {"mdxExplicit": true}},
                {"name": "0", "type": "string", "label": "src"},
            ],
            "diagnostics": []
        }))
        .unwrap()
    }

    /// The tag after `name` is set to `value` in the form.
    fn edit_shortcode(params: &str, name: &str, value: Value) -> String {
        let form = TagForm::Angle;
        let props = posto_core::shortcodes::parse_params(params, form).unwrap();
        let rows = prop_rows(Some(&shortcode_schema()), &props, form);
        assert!(rows.iter().any(|row| row.field.name == name), "{name}");
        assert!(!rows.iter().any(PropRow::is_expression));
        let before = prop_values(&rows, &props, form);
        let mut after = before.clone();
        after.insert(name.into(), value);
        let props = edited_props(&rows, &props, &before, &after, form);
        inline_source("x", form, Some(&props), "", None)
    }

    #[test]
    fn shortcode_parameters() {
        let edit = edit_shortcode;
        assert_eq!(edit("", "src", json!("a b")), "{{< x src=\"a b\" >}}");
        assert_eq!(
            edit("src=a", "width", json!(300)),
            "{{< x src=a width=300 >}}"
        );
        assert_eq!(
            edit("lazy=true", "lazy", json!(false)),
            "{{< x lazy=false >}}"
        );
        // Kept the way it was written, until that's not enough.
        assert_eq!(
            edit("width=\"3\"", "width", json!("4")),
            "{{< x width=\"4\" >}}"
        );
        assert_eq!(edit("other=3", "other", json!("4")), "{{< x other=4 >}}");
        assert_eq!(
            edit("other=3", "other", json!("4 5")),
            "{{< x other=\"4 5\" >}}"
        );
        assert_eq!(
            edit("src=\"a\"", "src", json!("a\nb")),
            "{{< x src=`a\nb` >}}"
        );
        // By position, there are no names.
        assert_eq!(edit("\"a\" 2", "0", json!("b")), "{{< x \"b\" 2 >}}");
        let rows = |params: &str| {
            let props = posto_core::shortcodes::parse_params(params, TagForm::Angle).unwrap();
            let rows = prop_rows(Some(&shortcode_schema()), &props, TagForm::Angle);
            rows.into_iter()
                .map(|row| row.field.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(rows("a 2"), ["0", "1"]);
        assert_eq!(rows(""), ["src", "width", "lazy"]);
    }

    #[test]
    fn content_that_is_not_markdown() {
        let props = with_content(&[], Some("\na --> b\n"));
        let rows = prop_rows(None, &props, TagForm::Angle);
        let before = prop_values(&rows, &props, TagForm::Angle);
        assert_eq!(before[CONTENT], json!("a --> b"));
        let mut after = before.clone();
        after.insert(CONTENT.into(), json!("c"));
        let edited = edited_props(&rows, &props, &before, &after, TagForm::Angle);
        let (props, content) = split_content(&edited, Some("\na --> b\n"));
        assert_eq!((props.len(), content.as_deref()), (0, Some("\nc\n")));
        assert_eq!(split_content(&edited, Some("a")).1.as_deref(), Some("c"));
        assert_eq!(split_content(&edited, None).1, None);
    }
}
