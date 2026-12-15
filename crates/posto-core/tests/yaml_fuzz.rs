//! Random edit scripts over awkward YAML. After every edit the document must
//! hold exactly the value a plain-JSON model of the same edit holds, read
//! back the same from its own text, never fall back to rewriting the whole
//! document, and leave every other top-level entry and every comment outside
//! the edited entry byte for byte as it was.

use posto_core::yaml::{js_value, EditError, StringStyle, YamlDoc};
use posto_core::PathSegment;
use serde_json::{json, Map, Value};

const BASES: &[&str] = &[
    "# Leading comment\ntitle: Hello world # trailing\ndate: 2024-01-15\ndraft: false\n\n# Tags below\ntags:\n  - one # first\n  # about two\n  - two\nauthor:\n  name: Ann\n  url: 'https://example.com'\n",
    "title: \"Quoted\"\nbody: |\n  Literal text\n  over lines\n\nfolded: >-\n  folded\n  text\nkept: |+\n  keep\n\nafter: 1\n",
    "list:\n- a\n- b\nnested:\n    deep:\n        key: value\n    other: [1, 2, 3]\nflow: {a: 1, b: [x, y]}\nempty:\nnull_value: ~\n",
    "---\ncount: 007\nhex: 0x1F\nfloat: 1.50\nexp: 1e3\ninf: .inf\nyes_string: yes\nmulti: plain\n  continued\n...\n",
    "a: 1\r\nb:\r\n  - x\r\n  - y: 2\r\n    z: 3\r\nc: \"crlf\"\r\n",
    "? explicit\n: value\n\"quoted key\": 1\n'single': 2\nanchored: &anc\n  inner: 1\ntagged: !!str 12\n",
    "items:\n  - id: one\n    title: One\n    tags: [a]\n  - id: two\n    title: Two\n  -\n  - - nested\n    - list\n",
    "",
    "# only a comment\n",
    "- root\n- list: 1\n  more: 2\n- [flow, item]\n",
    "multi: [\n  one,\n  two\n]\nmap: {\n  k: v\n}\nend: true",
    "tags: [\n  \"a\",\n  \"b\" # last\n]\nobj: {\n  \"k\": \"v\",\n}\n",
    "# head\n\nkey:   value   # spaced\nblock: >\n  folded\n  # not a comment\n\nlist: # list comment\n- x # x\n\n- y\nnested:\n  - - a\n    - b\n  - k: v\n    # inner\n    j: w\n# tail\n",
];

const STRINGS: &[&str] = &[
    "plain",
    "",
    " ",
    "two words",
    "123",
    "1.5",
    "0x1F",
    "true",
    "False",
    "null",
    "~",
    "yes",
    "2024-01-15",
    "2024-01-15T10:30:00Z",
    "a: b",
    "a:b",
    "# hash",
    "a #b",
    "a# b",
    "- dash",
    "-",
    "? q",
    "?",
    ": colon",
    "[x]",
    "{x}",
    "x, y",
    "*star",
    "&amp",
    "!bang",
    "%pct",
    "@at",
    "`tick",
    "|",
    ">",
    "'single'",
    "\"double\"",
    "it's",
    "say \"hi\"",
    "back\\slash",
    "tab\there",
    "line\nbreak",
    "two\n\nbreaks",
    "trailing\n",
    "\nleading",
    "  padded  ",
    "ends with space ",
    "cr\r\nlf",
    "\u{0}nul",
    "\u{7f}del",
    "\u{85}nel",
    "\u{a0}nbsp",
    "\u{2028}ls",
    "\u{feff}bom",
    "été 日本 🎉",
    "---",
    "--- doc",
    "...",
    "a\n---\nb",
    "x\n  indented",
    "This line is long enough to fold the quotes\nsecond line",
    "This line is long enough to fold\n\n\n spaced\n",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

fn random_value(rng: &mut Rng, depth: usize) -> Value {
    match rng.below(20) {
        0 | 1 if depth < 3 => Value::Array(
            (0..rng.below(4))
                .map(|_| random_value(rng, depth + 1))
                .collect(),
        ),
        2 | 3 if depth < 3 => {
            let mut map = Map::new();
            for _ in 0..rng.below(4) {
                let key = ["k", "name", "2", "x y", "a: b", "#", ""][rng.below(7)].to_string();
                map.insert(key, random_value(rng, depth + 1));
            }
            Value::Object(map)
        }
        4 => json!(rng.below(2000) as i64 - 1000),
        5 => json!([0.1, 1.5, -2.25, 1e21, 1e-7, 123456789.125, -0.0][rng.below(7)]),
        6 => json!(rng.chance(50)),
        7 => Value::Null,
        _ => json!(STRINGS[rng.below(STRINGS.len())]),
    }
}

/// A path into `value`, sometimes one step past what exists.
fn random_path(rng: &mut Rng, value: &Value) -> Vec<PathSegment> {
    let mut path = Vec::new();
    let mut current = value;
    loop {
        match current {
            Value::Array(items) if !items.is_empty() && rng.chance(60) => {
                let index = rng.below(items.len());
                path.push(PathSegment::Index(index));
                current = &items[index];
            }
            Value::Object(map) if !map.is_empty() && rng.chance(60) => {
                let index = rng.below(map.len());
                let (key, item) = map.iter().nth(index).expect("index in range");
                path.push(PathSegment::Key(key.clone()));
                current = item;
            }
            Value::Array(items) if rng.chance(15) => {
                path.push(PathSegment::Index(items.len() + rng.below(2)));
                return path;
            }
            _ if rng.chance(25) => {
                path.push(PathSegment::Key(
                    ["new", "title", "tags", "deep"][rng.below(4)].into(),
                ));
                if rng.chance(30) {
                    path.push(PathSegment::Key("child".into()));
                }
                return path;
            }
            _ => return path,
        }
    }
}

// ---- the plain-JSON model -------------------------------------------------

fn nest(path: &[PathSegment], value: Value) -> Result<Value, EditError> {
    let mut value = value;
    for segment in path.iter().rev() {
        value = match segment {
            PathSegment::Key(key) => {
                let mut map = Map::new();
                map.insert(key.clone(), value);
                Value::Object(map)
            }
            PathSegment::Index(0) => Value::Array(vec![value]),
            PathSegment::Index(_) => return Err(EditError::OutOfRange),
        };
    }
    Ok(value)
}

fn model_set(target: &mut Value, path: &[PathSegment], value: &Value) -> Result<(), EditError> {
    let Some((first, rest)) = path.split_first() else {
        *target = value.clone();
        return Ok(());
    };
    if target.is_null() {
        *target = nest(path, value.clone())?;
        return Ok(());
    }
    match (target, first) {
        (Value::Object(map), PathSegment::Key(key)) => match map.get_mut(key) {
            Some(child) => model_set(child, rest, value),
            None => {
                map.insert(key.clone(), nest(rest, value.clone())?);
                Ok(())
            }
        },
        (Value::Array(items), PathSegment::Index(index)) => {
            if *index < items.len() {
                model_set(&mut items[*index], rest, value)
            } else if *index == items.len() {
                items.push(nest(rest, value.clone())?);
                Ok(())
            } else {
                Err(EditError::OutOfRange)
            }
        }
        (Value::Array(_), PathSegment::Key(_)) => Err(EditError::NotACollection),
        _ => Err(EditError::NotACollection),
    }
}

fn model_at<'v>(value: &'v mut Value, path: &[PathSegment]) -> Option<&'v mut Value> {
    let mut current = value;
    for segment in path {
        current = match (current, segment) {
            (Value::Object(map), PathSegment::Key(key)) => map.get_mut(key)?,
            (Value::Array(items), PathSegment::Index(index)) => items.get_mut(*index)?,
            _ => return None,
        };
    }
    Some(current)
}

fn model_delete(value: &mut Value, path: &[PathSegment]) {
    let Some((last, parent)) = path.split_last() else {
        return;
    };
    match (model_at(value, parent), last) {
        (Some(Value::Object(map)), PathSegment::Key(key)) => {
            map.shift_remove(key);
        }
        (Some(Value::Array(items)), PathSegment::Index(index)) if *index < items.len() => {
            items.remove(*index);
        }
        _ => {}
    }
}

// ---- checks ----------------------------------------------------------------

/// Top-level `key:` entries of a block map document: the key line through
/// its last line that isn't blank or a comment (or through the line before
/// the next entry, with `whole`).
fn chunks_with(text: &str, whole: bool) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let starts: Vec<usize> = (0..lines.len())
        .filter(|&i| {
            let line = lines[i];
            !line.starts_with([
                ' ', '\t', '#', '-', '\r', '\n', '.', '%', ']', '}', '{', '[', ':',
            ]) && !line.is_empty()
        })
        .collect();
    let mut out = Vec::new();
    for (n, &start) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).copied().unwrap_or(lines.len());
        while end > start + 1 && !whole {
            let trimmed = lines[end - 1].trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed == "..." {
                end -= 1;
            } else {
                break;
            }
        }
        let line = lines[start];
        let key = match line.chars().next() {
            Some(quote @ ('"' | '\'')) => line[1..].split(quote).next().unwrap_or(""),
            _ => line.split(':').next().unwrap_or(""),
        };
        let key = key.to_string();
        out.push((key, lines[start..end].concat()));
    }
    out
}

fn chunks(text: &str) -> Vec<(String, String)> {
    chunks_with(text, false)
}

/// Lines that look like comments (some may be inside block scalars).
fn comments(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| line.starts_with('#'))
        .map(str::to_string)
        .collect()
}

#[test]
fn random_edits_keep_values_and_bytes() {
    // YAML_FUZZ_SCRIPTS / YAML_FUZZ_SEED run a longer or different search.
    let env = |name: &str, default: u64| {
        std::env::var(name)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default)
    };
    let mut rng = Rng(env("YAML_FUZZ_SEED", 0x9e37_79b9_7f4a_7c15).max(1));
    let mut edits = 0;
    for script in 0..env("YAML_FUZZ_SCRIPTS", 2500) as usize {
        let base = BASES[script % BASES.len()];
        let mut doc = if base.is_empty() {
            YamlDoc::empty_map()
        } else {
            YamlDoc::parse(base)
        };
        assert!(doc.error().is_none(), "{base:?}: {:?}", doc.error());
        let mut model = doc.to_value();
        let mut history = Vec::new();
        for _ in 0..1 + rng.below(6) {
            let before = doc.to_yaml();
            let before_was_map = doc.to_value().is_object();
            let path = random_path(&mut rng, &model);
            let value = random_value(&mut rng, 0);
            let style = if rng.chance(25) {
                StringStyle::Plain
            } else {
                StringStyle::DoubleQuoted
            };
            let kind = rng.below(10);
            let (ours, expected) = match kind {
                0..=4 => (
                    doc.try_set(&path, &value, style),
                    model_set(&mut model, &path, &value),
                ),
                5 | 6 => {
                    model_delete(&mut model, &path);
                    (doc.try_delete(&path), Ok(()))
                }
                7 => {
                    let result = match model_at(&mut model, &path) {
                        Some(Value::Array(items)) => {
                            items.push(value.clone());
                            Ok(())
                        }
                        _ => model_set(&mut model, &path, &json!([value.clone()])),
                    };
                    (doc.try_push(&path, &value, style), result)
                }
                8 => {
                    let index = rng.below(4);
                    if let Some(Value::Array(items)) = model_at(&mut model, &path) {
                        if index < items.len() {
                            items.remove(index);
                        }
                    }
                    (doc.try_remove_item(&path, index), Ok(()))
                }
                _ => {
                    let (from, to) = (rng.below(4), rng.below(4));
                    if let Some(Value::Array(items)) = model_at(&mut model, &path) {
                        if from < items.len() && to < items.len() {
                            let item = items.remove(from);
                            items.insert(to, item);
                        }
                    }
                    (doc.try_move_item(&path, from, to), Ok(()))
                }
            };
            model = js_value(&model);
            history.push(format!("op {kind} at {path:?} with {value}"));
            let context = format!(
                "script {script}: {}\n--- before\n{before}--- after\n{}",
                history.join("; "),
                doc.to_yaml()
            );
            assert_eq!(
                ours.is_ok(),
                expected.is_ok(),
                "{context}\nours {ours:?}, model {expected:?}"
            );
            assert_eq!(doc.fallback_count(), 0, "{context}");
            assert_eq!(doc.to_value(), model, "{context}");
            let reread = YamlDoc::parse(&doc.to_yaml());
            assert!(reread.error().is_none(), "{context}\n{:?}", reread.error());
            let reread_value = reread.to_value();
            let emptied = model.as_object().is_some_and(Map::is_empty);
            assert!(
                reread_value == model || emptied,
                "{context}\nreads back as {reread_value}"
            );
            let after = doc.to_yaml();
            // Entries other than the edited one keep their bytes.
            let touched = match path.first() {
                Some(PathSegment::Key(key)) if model.is_object() && before_was_map => {
                    Some(key.clone())
                }
                _ => None,
            };
            if let Some(touched) = touched {
                let now = chunks(&after);
                for (key, text) in chunks(&before) {
                    if key.trim_matches(['"', '\'']) != touched && !key.starts_with('?') {
                        assert!(
                            now.iter().any(|(_, t)| *t == text),
                            "{context}\nentry {key:?} changed:\n{text}"
                        );
                    }
                }
                let mut left = comments(&after);
                let inside: Vec<String> = chunks_with(&before, true)
                    .into_iter()
                    .filter(|(key, _)| key.trim_matches(['"', '\'']) == touched)
                    .flat_map(|(_, text)| comments(&text))
                    .collect();
                for comment in comments(&before) {
                    match left.iter().position(|c| *c == comment) {
                        Some(at) => {
                            left.remove(at);
                        }
                        None => assert!(
                            inside.contains(&comment),
                            "{context}\ncomment lost: {comment}"
                        ),
                    }
                }
            }
            edits += 1;
        }
    }
    assert!(edits > 5000);
}
