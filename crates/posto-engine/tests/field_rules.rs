//! Which values a field takes, and what it starts with. The phones' form decides
//! that itself while the user types (`packages/core/src/site/validate.ts` and
//! `packages/editor/src/formModel.ts`), so `packages/editor/test/field-rules.test.ts`
//! reads what's recorded here too.
//!
//! `POSTO_RECORD=1 cargo test -p posto-engine --test field_rules` writes the
//! answers again, for the cases that are in the file.

use posto_core::schema::validate::validate_form;
use posto_core::schema::values::empty_value;
use posto_core::Field;
use posto_engine::form_model::new_item_value;
use serde_json::{json, Map, Value};
use std::path::Path;

fn answer(case: &Value, name: &str, value: Option<Value>) -> Value {
    let mut case = case.as_object().expect("a case").clone();
    // Nothing and `null` aren't the same.
    match value {
        Some(value) => case.insert(name.into(), value),
        None => case.shift_remove(name),
    };
    Value::Object(case)
}

fn field(case: &Value) -> Field {
    serde_json::from_value(case["field"].clone()).expect("a field")
}

fn validated(case: &Value) -> Value {
    let mut values = Map::new();
    if let Some(value) = case.get("value") {
        values.insert("f".into(), value.clone());
    }
    let errors = validate_form(&[field(case)], &values).into_iter();
    let errors = errors.map(|(key, message)| (key, message.into())).collect();
    answer(case, "errors", Some(Value::Object(errors)))
}

fn valued(case: &Value) -> Value {
    let case = answer(case, "empty", empty_value(&field(case)));
    answer(&case, "item", new_item_value(&field(&case)))
}

#[test]
fn phones_have_the_same_rules_for_values() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/field_rules.json");
    let read = || -> Value {
        let text = std::fs::read_to_string(&path).expect("field_rules.json");
        serde_json::from_str(&text).expect("json")
    };
    let recorded = read();
    let cases = |name: &str| recorded[name].as_array().expect("cases").iter();
    let answers = json!({
        "validate": cases("validate").map(validated).collect::<Vec<_>>(),
        "values": cases("values").map(valued).collect::<Vec<_>>(),
    });
    if std::env::var_os("POSTO_RECORD").is_some() {
        let lines = |name: &str| {
            let cases = answers[name].as_array().expect("cases").iter();
            cases.map(Value::to_string).collect::<Vec<_>>().join(",\n")
        };
        let (validate, values) = (lines("validate"), lines("values"));
        let text = format!("{{\"validate\":[\n{validate}\n],\"values\":[\n{values}\n]}}\n");
        std::fs::write(&path, text).expect("written");
    }
    assert!(
        read() == answers,
        "field_rules.json is out of date: record it, and change the TypeScript with it"
    );
}
