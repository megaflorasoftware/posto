//! When a value counts as wrong: `schema::validate`.

use posto_core::schema::validate::validate_form;
use posto_core::Field;
use serde_json::{json, Map, Value};

fn errors(field: Value, value: Option<Value>) -> Vec<(String, String)> {
    let mut field = field;
    field["name"] = "f".into();
    let field: Field = serde_json::from_value(field).unwrap();
    let values: Map<String, Value> = value.into_iter().map(|value| ("f".into(), value)).collect();
    validate_form(&[field], &values).into_iter().collect()
}

fn error(field: Value, value: Option<Value>) -> Option<String> {
    errors(field, value)
        .into_iter()
        .next()
        .map(|(_, message)| message)
}

#[test]
fn required_means_the_key_is_there() {
    let text = json!({"type": "string", "required": true});
    assert_eq!(error(text.clone(), None).as_deref(), Some("f is required"));
    assert_eq!(
        error(text.clone(), Some(Value::Null)).as_deref(),
        Some("f is required")
    );
    assert_eq!(error(text, Some(json!(""))), None);
    let list = json!({"type": "string", "list": true, "required": true});
    assert_eq!(error(list.clone(), None).as_deref(), Some("f is required"));
    assert_eq!(error(list, Some(json!([]))), None);
    // Nothing but a path or an ID says something here.
    for kind in ["image", "reference"] {
        let field = json!({"type": kind, "required": true});
        assert_eq!(
            error(field, Some(json!(""))).as_deref(),
            Some("f is required")
        );
    }
}

#[test]
fn limits_apply_to_empty_values() {
    let text = json!({"type": "string", "options": {"minlength": 1}});
    assert_eq!(
        error(text, Some(json!(""))).as_deref(),
        Some("Must be at least 1 character")
    );
    let list = json!({"type": "string", "list": {"min": 1}});
    assert_eq!(
        error(list.clone(), Some(json!([]))).as_deref(),
        Some("Needs at least 1 item")
    );
    assert_eq!(error(list, None), None);
}

#[test]
fn a_value_of_another_kind_is_wrong() {
    let wrong = |kind: &str, value: Value| error(json!({"type": kind}), Some(value));
    assert_eq!(
        wrong("number", json!("5")).as_deref(),
        Some("Must be a number")
    );
    assert_eq!(
        wrong("number", json!("")).as_deref(),
        Some("Must be a number")
    );
    assert_eq!(
        wrong("boolean", json!("true")).as_deref(),
        Some("Must be true or false")
    );
    assert_eq!(wrong("date", json!("")).as_deref(), Some("Must be a date"));
    assert_eq!(
        wrong("string", json!(["a"])).as_deref(),
        Some("Must be text")
    );
    assert_eq!(
        wrong("object", json!("a")).as_deref(),
        Some("Must be a group of fields")
    );
    // Schemas that take text or a number are text fields, and frameworks read
    // dates in more spellings than Posto does.
    assert_eq!(wrong("string", json!(2024)), None);
    assert_eq!(wrong("date", json!("Jul 08 2022")), None);
}

#[test]
fn a_choice_is_of_its_own_kind() {
    let select =
        json!({"type": "select", "options": {"values": [1, "a", {"value": 2, "label": "Two"}]}});
    let ok = |value: Value| error(select.clone(), Some(value)).is_none();
    assert!(ok(json!(1)) && ok(json!(1.0)) && ok(json!("a")) && ok(json!(2)));
    assert!(!ok(json!("1")) && !ok(json!("")) && !ok(json!("Two")));
}

#[test]
fn a_missing_object_says_what_it_needs() {
    let seo = json!({"type": "object", "required": true, "fields": [
        {"name": "title", "type": "string", "required": true},
        {"name": "note", "type": "string"}
    ]});
    assert_eq!(
        errors(seo.clone(), None),
        [("f.title".into(), "title is required".into())]
    );
    assert_eq!(errors(seo, Some(json!({"title": ""}))), []);
    let optional =
        json!({"type": "object", "required": true, "fields": [{"name": "a", "type": "string"}]});
    assert_eq!(
        errors(optional.clone(), None),
        [("f".into(), "f is required".into())]
    );
    assert_eq!(errors(optional, Some(json!({}))), []);
}
