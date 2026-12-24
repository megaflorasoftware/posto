//! Checks the marked lexer port against marked 17.0.6 itself.
//!
//! `tests/golden/marked-tokens.json` comes from `scripts/golden/marked.mjs`:
//! the token streams marked produces for every CommonMark spec example plus
//! GFM, Unicode, line-ending, malformed and extension inputs. Every case must
//! match exactly.

use std::sync::{Arc, LazyLock};

use posto_richtext::markdown::marked::{
    rule_sources, Level, Lexer, LinkDef, Token, TokenizerExtension,
};
use regex::Regex;
use serde_json::{json, Map, Value};

const GOLDEN: &str = include_str!("golden/marked-tokens.json");

static CONTAINER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^:::([a-z]+)\n((?s:.*?))\n:::(?:\n|$)").unwrap());
static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^==([^=\n]+)==").unwrap());
static MUSTACHE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\{\{([^}\n]+)\}\}").unwrap());
static TRIPLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\{\{\{([^}\n]+)\}\}\}").unwrap());

/// The same extensions `marked.mjs` registers, in the same order.
struct Container;
struct Mark;
struct Mustache;
struct Triple;

impl TokenizerExtension for Container {
    fn name(&self) -> &str {
        "container"
    }
    fn level(&self) -> Level {
        Level::Block
    }
    fn start(&self, src: &str) -> Option<usize> {
        src.find(":::")
    }
    fn tokenize(&self, src: &str, lexer: &mut Lexer) -> Option<Token> {
        let caps = CONTAINER.captures(src)?;
        let children = lexer.block_tokens(&caps[2]);
        Some(Token {
            text: Some(caps[1].to_string()),
            nested: vec![children],
            ..Token::new("container", &caps[0])
        })
    }
}

impl TokenizerExtension for Mark {
    fn name(&self) -> &str {
        "mark"
    }
    fn level(&self) -> Level {
        Level::Inline
    }
    fn start(&self, src: &str) -> Option<usize> {
        src.find("==")
    }
    fn tokenize(&self, src: &str, lexer: &mut Lexer) -> Option<Token> {
        let caps = MARK.captures(src)?;
        let tokens = lexer.inline_tokens(&caps[1]);
        Some(Token {
            text: Some(caps[1].to_string()),
            tokens: Some(tokens),
            ..Token::new("mark", &caps[0])
        })
    }
}

fn simple_inline(re: &Regex, kind: &str, src: &str) -> Option<Token> {
    let caps = re.captures(src)?;
    Some(Token {
        text: Some(caps[1].to_string()),
        ..Token::new(kind, &caps[0])
    })
}

impl TokenizerExtension for Mustache {
    fn name(&self) -> &str {
        "mustache"
    }
    fn level(&self) -> Level {
        Level::Inline
    }
    fn start(&self, src: &str) -> Option<usize> {
        src.find("{{")
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        simple_inline(&MUSTACHE, "mustache", src)
    }
}

impl TokenizerExtension for Triple {
    fn name(&self) -> &str {
        "triple"
    }
    fn level(&self) -> Level {
        Level::Inline
    }
    fn start(&self, src: &str) -> Option<usize> {
        src.find("{{{")
    }
    fn tokenize(&self, src: &str, _lexer: &mut Lexer) -> Option<Token> {
        simple_inline(&TRIPLE, "triple", src)
    }
}

/// `to_json`, plus the container extension's `children`, at any depth.
fn token_json(token: &Token) -> Value {
    let mut value = token.to_json();
    let Value::Object(map) = &mut value else {
        return value;
    };
    if let Some(tokens) = &token.tokens {
        map.insert("tokens".into(), list_json(tokens));
    }
    if let Some(items) = &token.items {
        map.insert("items".into(), list_json(items));
    }
    let cells_json = |cells: &[posto_richtext::markdown::marked::TableCell]| {
        Value::Array(
            cells
                .iter()
                .map(|cell| {
                    let mut v = cell.to_json();
                    v["tokens"] = list_json(&cell.tokens);
                    v
                })
                .collect(),
        )
    };
    if let Some(header) = &token.header {
        map.insert("header".into(), cells_json(header));
    }
    if let Some(rows) = &token.rows {
        map.insert(
            "rows".into(),
            Value::Array(rows.iter().map(|r| cells_json(r)).collect()),
        );
    }
    if token.kind == "container" {
        if let Some(children) = token.nested.first() {
            map.insert("children".into(), list_json(children));
        }
    }
    value
}

fn list_json(tokens: &[Token]) -> Value {
    Value::Array(tokens.iter().map(token_json).collect())
}

fn links_json<'a>(links: impl Iterator<Item = (&'a String, &'a LinkDef)>) -> Value {
    let mut map = Map::new();
    for (tag, def) in links {
        let mut entry = Map::new();
        entry.insert("href".into(), json!(def.href));
        if let Some(title) = &def.title {
            entry.insert("title".into(), json!(title));
        }
        map.insert(tag.clone(), Value::Object(entry));
    }
    Value::Object(map)
}

/// The first place two JSON values differ, as a path.
fn first_difference(path: &str, expected: &Value, actual: &Value) -> Option<String> {
    match (expected, actual) {
        (Value::Object(e), Value::Object(a)) => {
            for (key, ev) in e {
                match a.get(key) {
                    Some(av) => {
                        if let Some(d) = first_difference(&format!("{path}.{key}"), ev, av) {
                            return Some(d);
                        }
                    }
                    None => return Some(format!("{path}.{key}: missing, expected {ev}")),
                }
            }
            a.keys()
                .find(|k| !e.contains_key(*k))
                .map(|k| format!("{path}.{k}: unexpected {}", a[k]))
        }
        (Value::Array(e), Value::Array(a)) => {
            for (i, (ev, av)) in e.iter().zip(a).enumerate() {
                if let Some(d) = first_difference(&format!("{path}[{i}]"), ev, av) {
                    return Some(d);
                }
            }
            (e.len() != a.len())
                .then(|| format!("{path}: expected {} items, got {}", e.len(), a.len()))
        }
        _ => (expected != actual).then(|| format!("{path}: expected {expected}, got {actual}")),
    }
}

fn golden() -> Value {
    serde_json::from_str(GOLDEN).expect("golden JSON parses")
}

#[test]
fn rule_sources_match_marked() {
    let golden = golden();
    let expected: Vec<(String, String, String)> = golden["rules"]
        .as_array()
        .expect("rules")
        .iter()
        .map(|r| {
            let s = |k: &str| r[k].as_str().unwrap_or_default().to_string();
            (s("name"), s("source"), s("flags"))
        })
        .collect();
    let actual: Vec<(String, String, String)> = rule_sources()
        .map(|(n, s, f)| (n.to_string(), s.to_string(), f.to_string()))
        .collect();
    assert_eq!(actual, expected);
}

#[test]
fn token_streams_match_marked() {
    let golden = golden();
    let cases = golden["cases"].as_array().expect("cases");
    let mut failures = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let src = case["src"].as_str().unwrap_or_default();
        let extensions: Vec<Arc<dyn TokenizerExtension>> = if case["ext"].as_bool() == Some(true) {
            vec![
                Arc::new(Container),
                Arc::new(Mark),
                Arc::new(Mustache),
                Arc::new(Triple),
            ]
        } else {
            Vec::new()
        };
        let mut lexer = Lexer::new(extensions);
        let tokens = lexer.lex(src);
        let actual =
            json!({ "tokens": list_json(&tokens), "links": links_json(lexer.links().iter()) });
        let expected = json!({ "tokens": case["tokens"], "links": case["links"] });
        if let Some(diff) = first_difference("", &expected, &actual) {
            failures.push(format!(
                "#{index} [{}] {src:?}\n    {diff}",
                case["group"].as_str().unwrap_or("")
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from marked:\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
    println!("{} of {} cases match marked", cases.len(), cases.len());
}
