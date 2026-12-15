//! Compares the MDX scanners and prop-field helpers with output recorded from
//! the TypeScript by `scripts/golden/mdx.mjs`.

use posto_core::mdx::*;
use serde_json::{json, Value};

fn golden() -> Value {
    let text = include_str!("golden/mdx.json");
    serde_json::from_str(text).expect("golden/mdx.json is valid JSON")
}

fn cases<'a>(golden: &'a Value, key: &str) -> &'a [Value] {
    golden[key]
        .as_array()
        .unwrap_or_else(|| panic!("missing {key}"))
}

fn str_of(value: &Value) -> &str {
    value.as_str().expect("a string")
}

fn to_json<T: serde::Serialize>(value: T) -> Value {
    serde_json::to_value(value).expect("serializable")
}

/// The generator's tagged encoding of a JavaScript value.
fn encode(value: &JsValue) -> Value {
    match value {
        JsValue::Undefined => json!({ "undefined": true }),
        JsValue::Null => json!({ "scalar": null }),
        JsValue::Bool(b) => json!({ "scalar": b }),
        JsValue::String(s) => json!({ "scalar": s }),
        JsValue::Number(n) => json!({ "number": js_number(*n) }),
        JsValue::Array(items) => json!({ "array": items.iter().map(encode).collect::<Vec<_>>() }),
        JsValue::Object(entries) => json!({
            "object": entries.iter().map(|(k, v)| json!([k, encode(v)])).collect::<Vec<_>>()
        }),
    }
}

fn decode(value: &Value) -> JsValue {
    if value.get("undefined").is_some() {
        return JsValue::Undefined;
    }
    if let Some(items) = value.get("array").and_then(Value::as_array) {
        return JsValue::Array(items.iter().map(decode).collect());
    }
    if let Some(entries) = value.get("object").and_then(Value::as_array) {
        let mut out = Vec::new();
        for entry in entries {
            JsValue::set(&mut out, str_of(&entry[0]).to_string(), decode(&entry[1]));
        }
        return JsValue::Object(out);
    }
    if let Some(number) = value.get("number") {
        return JsValue::Number(str_of(number).parse().expect("a number"));
    }
    JsValue::from_json(&value["scalar"])
}

/// `String(n)`, through the only public path that formats numbers.
fn js_number(n: f64) -> String {
    match js_value_prop("n", &JsValue::Number(n), true) {
        Some(prop) => prop.value,
        None => unreachable!("numbers always make a prop"),
    }
}

#[test]
fn element_scanners() {
    let golden = golden();
    for case in cases(&golden, "elements") {
        let src = str_of(&case["src"]);
        assert_eq!(
            to_json(scan_jsx_block(src)),
            case["jsx"],
            "scan_jsx_block {src:?}"
        );
        assert_eq!(
            to_json(scan_any_element(src)),
            case["any"],
            "scan_any_element {src:?}"
        );
        assert_eq!(scan_html_element(src), scan_any_element(src));
    }
}

#[test]
fn slots() {
    let golden = golden();
    for case in cases(&golden, "slots") {
        let children = case["children"].as_str();
        assert_eq!(
            to_json(split_slots(children)),
            case["buckets"],
            "{children:?}"
        );
    }
    for case in cases(&golden, "slotAttr") {
        let source = str_of(&case["source"]);
        assert_eq!(to_json(slot_attr(source)), case["value"], "{source:?}");
    }
    for case in cases(&golden, "assemble") {
        let named: Vec<(String, String)> = case["named"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|slot| (str_of(&slot["name"]).into(), str_of(&slot["text"]).into()))
            .collect();
        let default_content = str_of(&case["defaultContent"]);
        assert_eq!(
            to_json(assemble_slot_children(default_content, &named)),
            case["result"],
            "{case}"
        );
    }
}

#[test]
fn dedent_matches() {
    let golden = golden();
    for case in cases(&golden, "dedent") {
        let text = str_of(&case["text"]);
        assert_eq!(dedent(text), str_of(&case["result"]), "{text:?}");
    }
}

#[test]
fn props_and_values() {
    let golden = golden();
    for case in cases(&golden, "props") {
        let source = str_of(&case["source"]);
        let props = parse_props(source);
        assert_eq!(to_json(&props), case["props"], "parse_props {source:?}");
        let Some(props) = props else { continue };
        assert_eq!(
            serialize_jsx("Card", &props, None),
            str_of(&case["serialized"])
        );
        assert_eq!(
            serialize_jsx("Card", &props, Some("kids")),
            str_of(&case["withChildren"])
        );
        let values: Vec<Value> = props
            .iter()
            .map(|prop| match prop_js_value(prop) {
                PropValue::Unparsed => json!({ "unparsed": true }),
                PropValue::Value(value) => json!({ "value": encode(&value) }),
            })
            .collect();
        assert_eq!(Value::Array(values), case["values"], "values {source:?}");
    }
    for case in cases(&golden, "literals") {
        let src = str_of(&case["src"]);
        let prop = MdxProp {
            name: "p".into(),
            value: src.into(),
            kind: MdxPropKind::Expression,
        };
        let actual = match prop_js_value(&prop) {
            PropValue::Unparsed => json!({ "unparsed": true }),
            PropValue::Value(value) => json!({ "value": encode(&value) }),
        };
        assert_eq!(actual, case["value"], "literal {src:?}");
    }
    for case in cases(&golden, "jsValueProps") {
        let value = decode(&case["value"]);
        let required = case["required"].as_bool().unwrap_or(false);
        assert_eq!(
            to_json(js_value_prop("p", &value, required)),
            case["prop"],
            "js_value_prop {case}"
        );
    }
}

#[test]
fn imports() {
    let golden = golden();
    for case in cases(&golden, "importInfo") {
        let statement = str_of(&case["statement"]);
        assert_eq!(
            to_json(import_info(statement)),
            case["info"],
            "{statement:?}"
        );
    }
    for case in cases(&golden, "extractImports") {
        let markdown = str_of(&case["markdown"]);
        assert_eq!(
            to_json(extract_imports(markdown)),
            case["imports"],
            "{markdown:?}"
        );
        assert_eq!(
            to_json(split_leading_imports(markdown)),
            case["leading"],
            "{markdown:?}"
        );
    }
    for case in cases(&golden, "resolveImportPath") {
        let (file, spec) = (str_of(&case["file"]), str_of(&case["spec"]));
        assert_eq!(to_json(resolve_import_path(file, spec)), case["result"]);
    }
    for case in cases(&golden, "relativeImportPath") {
        let (from, to) = (str_of(&case["from"]), str_of(&case["to"]));
        assert_eq!(relative_import_path(from, to), str_of(&case["result"]));
    }
    for case in cases(&golden, "componentName") {
        let file = str_of(&case["file"]);
        assert_eq!(
            component_name_from_file(file),
            str_of(&case["name"]),
            "{file:?}"
        );
    }
}

#[test]
fn astro_sources() {
    let golden = golden();
    for case in cases(&golden, "astro") {
        let source = str_of(&case["source"]);
        assert_eq!(
            to_json(parse_astro_slots(source)),
            case["slots"],
            "{source:?}"
        );
        assert_eq!(
            to_json(parse_astro_props(source, &[])),
            case["props"],
            "{source:?}"
        );
        assert_eq!(
            to_json(parse_astro_props_type(source, &[])),
            case["propsType"],
            "{source:?}"
        );
        assert_eq!(
            to_json(parse_astro_exported_type(source, "Props")),
            case["exportedProps"],
            "{source:?}"
        );
    }
    for case in cases(&golden, "typeMembers") {
        let body = str_of(&case["body"]);
        assert_eq!(to_json(parse_type_members(body)), case["defs"], "{body:?}");
    }
}
