//! Compares the MDX scanners and prop-field helpers with output recorded from
//! the TypeScript by `scripts/golden/mdx.mjs`. Where Posto deliberately does
//! something else now, the case is listed with what it does.

mod project_support;

use posto_core::js::ast::{Arena, Module};
use posto_core::js::modules::Modules;
use posto_core::mdx::*;
use project_support::MemoryIo;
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

/// What to expect of a case: the recorded result, unless it's in `changed`.
fn expected(recorded: &Value, key: &str, changed: &[(&str, Value)]) -> Value {
    let change = changed.iter().find(|(case, _)| *case == key);
    change.map_or_else(|| recorded.clone(), |(_, value)| value.clone())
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
    // Anything the JavaScript parser says is a literal.
    let changed = [
        (
            "{ b: 1, 2: 'two', a: 3, 1: 'one' }",
            json!({"value": {"object": [
                ["1", {"scalar": "one"}], ["2", {"scalar": "two"}],
                ["b", {"number": "1"}], ["a", {"number": "3"}]
            ]}}),
        ),
        ("`tpl`", json!({"value": {"scalar": "tpl"}})),
        ("1.", json!({"value": {"number": "1"}})),
    ];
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
        assert_eq!(
            actual,
            expected(&case["value"], src, &changed),
            "literal {src:?}"
        );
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
    let changed = [
        (
            "import * as ns from \"z\";",
            json!({"names": ["ns"], "spec": "z"}),
        ),
        (
            "import type { T } from \"t\";",
            json!({"names": ["T"], "spec": "t"}),
        ),
        // Not JavaScript, so nothing is known about it.
        (
            "import { alias as } from \"a\"",
            json!({"names": [], "spec": null}),
        ),
    ];
    for case in cases(&golden, "importInfo") {
        let statement = str_of(&case["statement"]);
        assert_eq!(
            to_json(import_info(statement)),
            expected(&case["info"], statement, &changed),
            "{statement:?}"
        );
    }
    for case in cases(&golden, "extractImports") {
        let markdown = str_of(&case["markdown"]);
        assert_eq!(
            to_json(split_leading_imports(markdown)),
            case["leading"],
            "{markdown:?}"
        );
    }
    for case in cases(&golden, "relativeImportPath") {
        let (from, to) = (str_of(&case["from"]), str_of(&case["to"]));
        assert_eq!(relative_import_path(from, to), str_of(&case["result"]));
    }
    // Always a name JSX and the body editor take.
    let changed = [
        (".hidden", json!("Component")),
        ("über-card.astro", json!("UberCard")),
        ("ßeta.astro", json!("Eta")),
        ("😀-face.astro", json!("Face")),
        ("", json!("Component")),
    ];
    for case in cases(&golden, "componentName") {
        let file = str_of(&case["file"]);
        assert_eq!(
            to_json(component_name_from_file(file)),
            expected(&case["name"], file, &changed),
            "{file:?}"
        );
    }
}

/// The props of a component, as the TypeScript lists them.
fn declared(source: &str) -> (Value, Value) {
    let io = MemoryIo::new([("/site/Card.astro", source)]);
    let arena = Arena::default();
    let found = component_props("/site/Card.astro", &Modules::new(&arena, &io));
    let props = found
        .props
        .iter()
        .filter(|prop| is_prop_name(&prop.name))
        .map(|prop| json!({"name": prop.name, "optional": prop.optional, "type": prop.text}));
    let data = match found.data.as_slice() {
        [ContentType::Entry { collection, path }] => {
            let path: String = path.iter().map(|name| format!("['{name}']")).collect();
            json!(format!("CollectionEntry<'{collection}'>{path}"))
        }
        _ => Value::Null,
    };
    (props.collect(), data)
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
        // Without frontmatter there is no script.
        let fenced = match source.starts_with("interface") {
            true => format!("---\n{source}\n---"),
            false => source.to_string(),
        };
        let (props, data) = declared(&fenced);
        assert_eq!(props, case["props"], "{source:?}");
        assert_eq!(data, case["propsType"], "{source:?}");
    }
    let changed = [
        // The arrow's `>` no longer hides the rest.
        (
            "fn: (x: number) => void; g: Array<string>",
            json!([
                {"name": "fn", "optional": false, "type": "(x: number) => void"},
                {"name": "g", "optional": false, "type": "Array<string>"}
            ]),
        ),
        // Not TypeScript.
        ("a: string;;;", json!([])),
    ];
    for case in cases(&golden, "typeMembers") {
        let body = str_of(&case["body"]);
        let (props, _) = declared(&format!("---\ninterface Props {{\n{body}\n}}\n---"));
        assert_eq!(props, expected(&case["defs"], body, &changed), "{body:?}");
    }
}

#[test]
fn statements_with_syntax_errors_bind_nothing() {
    let arena = Arena::default();
    assert!(!Module::parse(&arena, "a.ts", "import {").valid);
    assert!(import_bindings("import {").is_empty());
}
