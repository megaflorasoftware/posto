//! Checks posto_core::yaml against npm `yaml` as recorded by
//! scripts/golden/yaml.mjs.

use posto_core::yaml::{parse_value, StringStyle, YamlDoc};
use posto_core::PathSegment;
use serde_json::Value;

fn golden() -> Value {
    serde_json::from_str(include_str!("golden/yaml.json")).expect("golden/yaml.json parses")
}

/// JSON equality with numbers compared as doubles and key order checked.
pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((ka, va), (kb, vb))| ka == kb && same(va, vb))
        }
        _ => a == b,
    }
}

fn path(value: &Value) -> Vec<PathSegment> {
    value
        .as_array()
        .expect("path array")
        .iter()
        .map(|segment| match segment {
            Value::String(key) => PathSegment::Key(key.clone()),
            Value::Number(index) => PathSegment::Index(index.as_u64().expect("index") as usize),
            other => panic!("bad path segment {other}"),
        })
        .collect()
}

const TIMESTAMP: &str =
    r"^\d{4}-\d{2}-\d{2}(?:[Tt ]\d{2}:\d{2}:\d{2}(?:\.\d+)?(?:Z|[+-]\d{2}(?::?\d{2})?)?)?$";

/// Runs one op the way `packages/core/src/pagescms/frontmatter.ts` does.
fn apply(doc: &mut YamlDoc, op: &Value) {
    let p = path(&op["path"]);
    match op["op"].as_str().expect("op") {
        "set" => {
            let value = &op["value"];
            let date = op["date"].as_bool().unwrap_or(false);
            let plain_date = date
                && value
                    .as_str()
                    .is_some_and(|text| regex::Regex::new(TIMESTAMP).unwrap().is_match(text));
            let style = if plain_date {
                StringStyle::Plain
            } else {
                StringStyle::DoubleQuoted
            };
            doc.set(&p, value, style);
        }
        "delete" => doc.delete(&p),
        "push" => doc.push(&p, &op["value"], StringStyle::DoubleQuoted),
        "remove" => doc.remove_item(&p, op["index"].as_u64().unwrap() as usize),
        "move" => doc.move_item(
            &p,
            op["from"].as_u64().unwrap() as usize,
            op["to"].as_u64().unwrap() as usize,
        ),
        other => panic!("unknown op {other}"),
    }
}

#[test]
fn parse_matches_npm_yaml() {
    let golden = golden();
    let mut failures = Vec::new();
    for case in golden["parse"].as_array().unwrap() {
        let source = case["source"].as_str().unwrap();
        let actual = parse_value(source);
        match (&case["error"], actual) {
            (Value::String(_), Ok(value)) => {
                failures.push(format!("{source:?}: expected an error, got {value}"))
            }
            (Value::String(_), Err(message)) => {
                if !message.contains("line") {
                    failures.push(format!("{source:?}: error without a line: {message}"));
                }
            }
            (_, Err(message)) => failures.push(format!("{source:?}: unexpected error {message}")),
            (_, Ok(value)) => {
                if !same(&value, &case["value"]) {
                    failures.push(format!(
                        "{source:?}:\n  expected {}\n  got      {value}",
                        case["value"]
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Cases where the output knowingly differs from npm `yaml`'s: name, why, and
/// the port's output. All of them leave the user's own bytes alone where npm
/// `yaml` reformats. The value must still match npm `yaml`'s exactly.
const KNOWN_DIFFERENCES: &[(&str, &str, &str)] = &[
    (
        "set over comment",
        "keeps the comment on the edited line (npm drops it)",
        "title: \"Updated\" # keep me\nnext: 2\n",
    ),
    (
        "set over double quoted",
        "keeps the comment on the edited line",
        "a: \"y\" # c\n",
    ),
    (
        "set over block keep",
        "the kept blank line of a `|+` scalar stays as a blank line",
        "a: \"flat\"\n\nb: 2\n",
    ),
    (
        "new key before trailing comment",
        "npm adds a blank line before a trailing comment",
        "a: 1\nb: \"x\"\n# trailing\n",
    ),
    (
        "new key four-space indent",
        "npm re-indents the untouched map to two spaces",
        "a:\n    b: 1\n    c: \"x\"\n",
    ),
    (
        "new key in flow map",
        "npm re-pads the untouched flow map",
        "m: {a: 1, b: \"x\"}\n",
    ),
    (
        "new key in multi-line flow map",
        "npm joins the untouched flow map onto one line",
        "m: {\n  a: 1,\n  b: 2, c: \"x\"\n}\n",
    ),
    (
        "scalar with comment to list",
        "keeps the comment, after the key",
        "a: # note\n  - \"p\"\nb: 2\n",
    ),
    (
        "list replaced by shorter list",
        "updates items in place, so their comments stay",
        "tags:\n  - \"x\" # first\n  # about b\n  - \"y\"\n",
    ),
    (
        "map replaced by map",
        "updates keys in place, so their comments stay",
        "obj:\n  a: 10 # one\n  b: 2\n",
    ),
    (
        "indentless list replaced",
        "keeps the file's unindented list style",
        "tags:\n- \"c\"\nnext: 1\n",
    ),
    (
        "push nested list item",
        "npm re-pads the untouched flow list",
        "items:\n  - [1]\n  - - 2\n    - 3\n",
    ),
    (
        "push indentless",
        "keeps the file's unindented list style",
        "tags:\n- a\n- \"b\"\nnext: 1\n",
    ),
    (
        "push flow",
        "npm re-pads the flow list",
        "tags: [a, b, \"c\"]\n",
    ),
    (
        "push after comment",
        "npm adds a blank line before a trailing comment",
        "tags:\n  - a # c\n  - \"b\"\n# end\n",
    ),
    ("remove flow", "npm re-pads the flow list", "tags: [a]\n"),
    ("move flow", "npm re-pads the flow list", "l: [b, c, a]\n"),
    (
        "set in flow seq",
        "npm re-pads the flow list",
        "l: [\"x\", { k: \"v\" }]\n",
    ),
    (
        "delete key with comment above",
        "comment lines above a deleted key stay",
        "a: 1\n# about b\nc: 3\n",
    ),
    (
        "delete in flow map",
        "npm re-pads the flow map",
        "m: {a: 1}\n",
    ),
    (
        "crlf edit",
        "keeps CRLF line endings (npm writes LF)",
        "a: \"y\"\r\nb:\r\n  - x\r\n  - \"z\"\r\nc:\r\n  d: 1\r\n",
    ),
    (
        "explicit key",
        "keeps the explicit `? key` form",
        "? a\n: \"x\"\nb: 2\nc: \"y\"\n",
    ),
    (
        "tab after colon",
        "keeps the spacing after the colon",
        "a:\t\"y\"\n",
    ),
    (
        "extra spaces after colon",
        "keeps the spacing after the colon",
        "a:    \"y\"\n",
    ),
    (
        "comment between key and block",
        "keeps the comment, after the new value",
        "a: \"flat\" # note\n",
    ),
];

fn check_edits(group: &str) {
    let golden = golden();
    let mut failures = Vec::new();
    let verbose = std::env::var("YAML_GOLDEN_VERBOSE").is_ok();
    for case in golden[group].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut doc = match case["source"].as_str() {
            Some(source) => YamlDoc::parse(source),
            None => YamlDoc::empty_map(),
        };
        for op in case["ops"].as_array().unwrap() {
            apply(&mut doc, op);
        }
        if doc.fallback_count() > 0 {
            failures.push(format!("{name}: an edit fell back to a rewrite"));
        }
        if case.get("throws").is_some() {
            // npm `yaml` throws; the port may do better, but must stay valid.
            assert!(YamlDoc::parse(&doc.to_yaml()).error().is_none(), "{name}");
            continue;
        }
        let value = doc.to_value();
        if !same(&value, &case["value"]) {
            failures.push(format!(
                "{name}: value\n  expected {}\n  got      {value}",
                case["value"]
            ));
            continue;
        }
        let reparsed = YamlDoc::parse(&doc.to_yaml());
        if !same(&reparsed.to_value(), &case["value"])
            && !(value.as_object().is_some_and(|m| m.is_empty()))
        {
            failures.push(format!(
                "{name}: written text reads back as {}",
                reparsed.to_value()
            ));
        }
        let expected = case["output"].as_str().unwrap();
        let actual = doc.to_yaml();
        match KNOWN_DIFFERENCES
            .iter()
            .find(|(known, _, _)| *known == name)
        {
            // The difference is pinned: the port's own output is checked.
            Some((_, _, ours)) if actual != *ours => failures.push(format!(
                "{name}: output\n--- expected (port)\n{ours}--- got\n{actual}---"
            )),
            Some(_) => {}
            None if actual != expected => {
                failures.push(format!(
                    "{name}: output\n--- expected\n{expected}--- got\n{actual}---"
                ));
                if let Ok(dump) = std::env::var("YAML_GOLDEN_DUMP") {
                    let line = serde_json::json!({ "name": name, "ours": actual }).to_string();
                    let mut existing = std::fs::read_to_string(&dump).unwrap_or_default();
                    existing.push_str(&line);
                    existing.push('\n');
                    std::fs::write(&dump, existing).unwrap();
                }
            }
            None => {}
        }
    }
    if verbose {
        eprintln!("{}", failures.join("\n"));
    }
    assert!(
        failures.is_empty(),
        "{} failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn edits_match_npm_yaml() {
    check_edits("edits");
}

#[test]
fn random_edits_match_npm_yaml() {
    check_edits("random");
}
