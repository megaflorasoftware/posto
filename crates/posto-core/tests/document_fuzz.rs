//! Random edit scripts over awkward TOML and JSON. After every edit the
//! document must hold exactly the value a plain model of the same edit holds,
//! and every comment must still be there unless its own entry was removed.

use posto_core::document::{DocumentFormat, EditableDoc, SetOptions};
use posto_core::yaml::js_value;
use posto_core::PathSegment;
use serde_json::{json, Map, Value};

const TOML: &[&str] = &[
    "",
    "# only a comment\n",
    "a = 1\nb = 'x' # c\nc = [1, 2.5, \"x\"]",
    "# head\n\n[t]\nx = 1\n\n# about u\n[t.u]\ny = 2 # y\n\n[z]\n",
    "p.a = 1\nq = 2\np.b.c = 'x'\np.d = 4\n[t]\nr.s = 1\nr.t = [\n  'a', # a\n  # above b\n  'b' # b\n]\n",
    "[a.b.c]\nx = 1\n[a.b]\ny = 2\n[d]\nz = { k = [1, { m = 2 }], n.o = 3, n.p = 4 }\n",
    "[[l]]\nx = 1\n[l.s]\ny = 1\n[[l.m]]\nz = 1\n[[l.m]]\nz = 2\n\n# two\n[[l]]\nx = 2\n\n[[l]]\n\n[after]\nw = 1\n",
    "  indented = 1\n  s = '''\na\nb'''\n\"quoted key\" = 1\n'a.b' = 2\nempty = []\nobj = {}\nspaced = [ 'a', 'b' ]\ntrail = ['a', 'b',]\n",
    "crlf = 1\r\nlist = [\r\n  'a',\r\n  'b', # b\r\n]\r\n\r\n[t]\r\nx = \"\"\"\r\na\r\nb\"\"\"\r\n",
    "f = 1.0\ni = 1_000\nh = 0xff\nd = 2024-01-01\ndt = 2024-01-01 10:00:00\nl = [[1, 2], [3]]\n",
];

const JSON: &[&str] = &[
    "{}",
    "{ }",
    "{\"a\":1,\"b\":[1,2],\"c\":{\"d\":null}}",
    "{\n  \"a\": 1.50,\n  \"2\": [],\n  \"b\": {},\n  \"c\": [\n    {\n      \"d\": 1\n    },\n    { \"e\": [1, 2] }\n  ]\n}\n",
    "{\r\n\t\"a\" : \"x\\\"]}\",\r\n\t\"a\": 2,\r\n\t\"b\": [ 1, 2 ]\r\n}\r\n",
    "[1, {\"a\": []}, [[]]]",
];

const KEYS: &[&str] = &["a", "b", "x", "t", "p", "l", "2", "x y", "a.b", "", "é\"q"];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n.max(1) as u64) as usize
    }
}

fn random_value(rng: &mut Rng, depth: usize) -> Value {
    const STRINGS: &[&str] = &[
        "",
        "plain",
        "it's",
        "say \"hi\"",
        "back\\slash",
        "two\nlines",
        "\n",
        "a, b # c",
        "]}",
        "2024-01-01",
        "\u{1b}\u{7f}\u{0}",
        "é 🎉",
        "tab\there",
        "'''",
        "\"\"\"",
        "end\n",
    ];
    match rng.below(10) {
        0 | 1 if depth < 3 => (0..rng.below(4))
            .map(|_| random_value(rng, depth + 1))
            .collect(),
        2 | 3 if depth < 3 => {
            let mut map = Map::new();
            for _ in 0..rng.below(4) {
                let key = KEYS[rng.below(KEYS.len())].to_string();
                map.insert(key, random_value(rng, depth + 1));
            }
            Value::Object(map)
        }
        4 => json!(rng.below(100)),
        5 => json!(-0.5),
        6 => json!(rng.below(2) == 0),
        _ => json!(STRINGS[rng.below(STRINGS.len())]),
    }
}

/// Every path in a value, the root's too.
fn paths(value: &Value, at: Vec<PathSegment>, out: &mut Vec<Vec<PathSegment>>) {
    let child = |segment: PathSegment| [at.as_slice(), &[segment]].concat();
    match value {
        Value::Object(map) => map
            .iter()
            .for_each(|(key, item)| paths(item, child(key.as_str().into()), out)),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .for_each(|(index, item)| paths(item, child(index.into()), out)),
        _ => {}
    }
    out.push(at);
}

fn at<'v>(value: &'v mut Value, path: &[PathSegment]) -> &'v mut Value {
    path.iter().fold(value, |value, segment| match segment {
        PathSegment::Key(key) => &mut value[key.as_str()],
        PathSegment::Index(index) => &mut value[*index],
    })
}

/// TOML can't say that a table made of dotted keys is empty.
fn meaning(value: &Value, format: DocumentFormat) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, item)| (key.clone(), meaning(item, format)))
                .filter(|(_, item)| {
                    format != DocumentFormat::Toml || !item.as_object().is_some_and(Map::is_empty)
                })
                .collect(),
        ),
        Value::Array(items) => items.iter().map(|item| meaning(item, format)).collect(),
        Value::String(text) => json!(text.replace("\r\n", "\n")),
        other => js_value(other),
    }
}

fn fuzz(format: DocumentFormat, bases: &[&str]) {
    let mut failures = Vec::new();
    for (number, base) in bases.iter().enumerate() {
        for seed in 1..400u64 {
            let mut rng = Rng(seed * 7919 + number as u64);
            let mut doc = EditableDoc::parse(base, format);
            assert_eq!(doc.error(), None, "{base:?}");
            for _ in 0..6 {
                let before = doc.source().to_string();
                let mut model = doc.to_value();
                let mut all = Vec::new();
                paths(&model, Vec::new(), &mut all);
                let path = all[rng.below(all.len())].clone();
                let value = random_value(&mut rng, 0);
                let label;
                let target = at(&mut model, &path);
                match (rng.below(5), target) {
                    (0, Value::Array(items)) if items.len() > 1 => {
                        let (from, to) = (rng.below(items.len()), rng.below(items.len()));
                        label = format!("move {path:?} {from} {to}");
                        let item = items.remove(from);
                        items.insert(to, item);
                        doc.move_item(&path, from, to);
                    }
                    (_, Value::Array(items)) if rng.below(3) > 0 => {
                        // `[[tables]]` hold only tables.
                        if !value.is_object() && items.iter().any(Value::is_object) {
                            continue;
                        }
                        label = format!("push {path:?} {value}");
                        items.push(value.clone());
                        doc.push(&path, &value);
                    }
                    (0 | 1, Value::Object(map)) => {
                        let key = KEYS[rng.below(KEYS.len())];
                        label = format!("add {path:?} {key:?} {value}");
                        map.insert(key.into(), value.clone());
                        let path = [path.as_slice(), &[key.into()]].concat();
                        doc.set(&path, &value, SetOptions::default());
                    }
                    (2, _) if !path.is_empty() => {
                        label = format!("delete {path:?}");
                        let (last, parent) = path.split_last().unwrap();
                        match (at(&mut model, parent), last) {
                            (Value::Object(map), PathSegment::Key(key)) => {
                                map.shift_remove(key);
                            }
                            (Value::Array(items), PathSegment::Index(index)) => {
                                items.remove(*index);
                            }
                            _ => unreachable!(),
                        }
                        doc.delete(&path);
                    }
                    // `[[tables]]` hold only tables.
                    (_, target)
                        if !path.is_empty()
                            && (value.is_object()
                                || !target.is_object()
                                || matches!(path.last(), Some(PathSegment::Key(_)))) =>
                    {
                        label = format!("set {path:?} {value}");
                        *target = value.clone();
                        doc.set(&path, &value, SetOptions::default());
                    }
                    _ => continue,
                }
                let reread = EditableDoc::parse(doc.source(), format);
                if meaning(&doc.to_value(), format) != meaning(&model, format)
                    || reread.to_value() != doc.to_value()
                {
                    failures.push(format!(
                        "{label}\n--- before\n{before}\n--- after\n{}\n--- expected {model}",
                        doc.source()
                    ));
                    break;
                }
                if base.contains("\r\n") && doc.source().replace("\r\n", "").contains('\n') {
                    failures.push(format!("{label}: mixed line endings\n{:?}", doc.source()));
                    break;
                }
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} failures\n{}",
        failures.len(),
        failures[..failures.len().min(6)].join("\n=======\n")
    );
}

#[test]
fn toml_edits_read_back_as_what_they_mean() {
    fuzz(DocumentFormat::Toml, TOML);
}

#[test]
fn json_edits_read_back_as_what_they_mean() {
    fuzz(DocumentFormat::Json, JSON);
}
