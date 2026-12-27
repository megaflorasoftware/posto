//! An edit changes the value it names and nothing else, so an alias of a value
//! that changes, moves or goes gets the value written out.

use posto_core::document::{DocumentFormat, EditableDoc, SetOptions};
use posto_core::PathSegment;
use serde_json::{json, Value};

fn path(text: &str) -> Vec<PathSegment> {
    let parts = text.split('.').filter(|part| !part.is_empty());
    parts
        .map(|part| match part.parse::<usize>() {
            Ok(index) => index.into(),
            Err(_) => part.into(),
        })
        .collect()
}

fn edited(source: &str, edit: impl FnOnce(&mut EditableDoc)) -> String {
    let mut doc = EditableDoc::parse(source, DocumentFormat::Yaml);
    assert_eq!(doc.error(), None);
    edit(&mut doc);
    doc.source().to_string()
}

fn set(source: &str, at: &str, value: Value) -> String {
    edited(source, |doc| {
        doc.set(&path(at), &value, SetOptions::default())
    })
}

#[test]
fn an_alias_keeps_its_value_when_the_original_changes() {
    assert_eq!(
        set(
            "cover: &c /a.png # main\nog: *c # shared\nalt: 'x'\n",
            "cover",
            json!("/b.png")
        ),
        "cover: &c \"/b.png\" # main\nog: /a.png # shared\nalt: 'x'\n"
    );
    // As it was written.
    assert_eq!(
        set("a: &a '007'\nb: [*a, 1]\n", "a", json!("8")),
        "a: &a \"8\"\nb: ['007', 1]\n"
    );
}

#[test]
fn an_alias_of_a_map_keeps_what_was_in_it() {
    let source = "home: &h\n  title: Home\n  tags: [a]\nabout: *h\nother: &o 1\nuses: *o\n";
    let doc = |text: &str| EditableDoc::parse(text, DocumentFormat::Yaml).to_value();
    let after = set(source, "home.title", json!("Start"));
    assert_eq!(
        doc(&after),
        json!({
            "home": {"title": "Start", "tags": ["a"]},
            "about": {"title": "Home", "tags": ["a"]},
            "other": 1, "uses": 1
        })
    );
    // Those of other values stay.
    assert!(after.ends_with("other: &o 1\nuses: *o\n"), "{after}");
}

#[test]
fn an_alias_outlives_an_original_that_goes_or_moves() {
    let list = "- label: &l Home\n  url: /\n- label: *l\n  url: /home\n- label: Blog\n";
    assert_eq!(
        edited(list, |doc| doc.delete(&path("0"))),
        "- label: Home\n  url: /home\n- label: Blog\n"
    );
    assert_eq!(
        edited(list, |doc| doc.move_item(&[], 0, 1)),
        "- label: Home\n  url: /home\n- label: &l Home\n  url: /\n- label: Blog\n"
    );
    // What's in an alias is edited there alone.
    let after = set("- &h\n  a: 1 # one\n  b: 2\n- *h\n", "1.a", json!(3));
    assert_eq!(after, "- &h\n  a: 1 # one\n  b: 2\n- a: 3 # one\n  b: 2\n");
    // Nothing has to change for these.
    let kept = edited(list, |doc| doc.move_item(&[], 2, 0));
    assert!(kept.contains("label: *l"), "{kept}");
    let kept = edited(list, |doc| doc.delete(&path("1")));
    assert_eq!(kept, "- label: &l Home\n  url: /\n- label: Blog\n");
}

/// Random edits of documents full of aliases mean the same as on plain values.
#[test]
fn edits_mean_the_same_with_aliases_as_without() {
    const BASES: &[&str] = &[
        "a: &a 1\nb: *a\nc:\n  - *a\n  - &d {x: *a, y: two}\n  - *d\ne: *d\n",
        "- &one\n  id: one\n  tags: &t\n    - x\n    - 'y: z'\n- id: two\n  tags: *t\n- *one\n- id: &i four\n  of: *i\n",
        "base: &b\n  text: &t |\n    two\n    lines\n  n: 007\nuse: {<<: *b, text: *t}\nlast: *t # end\n",
        "a: &x one\r\nb: *x\r\na2: &x two\r\nb2: *x\r\n",
    ];
    fn all(value: &Value, at: &[PathSegment], out: &mut Vec<Vec<PathSegment>>) {
        let mut child = |segment: PathSegment, value: &Value| {
            let path = [at, &[segment]].concat();
            out.push(path.clone());
            all(value, &path, out);
        };
        match value {
            Value::Array(items) => {
                let items = items.iter().enumerate();
                items.for_each(|(index, item)| child(index.into(), item));
            }
            Value::Object(map) => {
                let items = map.iter();
                items.for_each(|(key, item)| child(key.as_str().into(), item));
            }
            _ => {}
        }
    }
    let mut state = 7u64;
    let mut below = |n: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as usize % n
    };
    for round in 0..4000 {
        let mut doc = EditableDoc::parse(BASES[round % BASES.len()], DocumentFormat::Yaml);
        for _ in 0..3 {
            let before = doc.to_value();
            let mut paths = Vec::new();
            all(&before, &[], &mut paths);
            if paths.is_empty() {
                break;
            }
            let path = paths[below(paths.len())].clone();
            // On a copy without aliases.
            let mut plain = EditableDoc::parse(
                &serde_json::to_string(&before).unwrap(),
                DocumentFormat::Json,
            );
            let value = [json!("new"), json!({"k": ["v"]}), json!(5)][below(3)].clone();
            let (kind, to) = (below(3), below(3));
            for doc in [&mut doc, &mut plain] {
                match (kind, path.split_last()) {
                    (0, _) => doc.delete(&path),
                    (1, Some((PathSegment::Index(from), list))) => doc.move_item(list, *from, to),
                    _ => doc.set(&path, &value, SetOptions::default()),
                }
            }
            let after = doc.to_value();
            assert_eq!(after, plain.to_value(), "{path:?}\n{}", doc.source());
            if after == json!({}) {
                break;
            }
            let read = EditableDoc::parse(doc.source(), DocumentFormat::Yaml);
            assert_eq!(read.to_value(), after, "{}", doc.source());
        }
    }
}
