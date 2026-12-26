//! Values of another shape than their field's in the form: what the control
//! can't show, an edit would write over.

use posto_core::project::detect::ProjectType;
use posto_core::{Collection, DataEntryRef, PathSegment, SiteConfig};
use posto_engine::file_groups::data_group;
use posto_engine::form::{Control, FieldRow, Form, FormContext};
use serde_json::{json, Map, Value};

fn posts() -> Collection {
    serde_json::from_value(json!({
        "name": "posts", "type": "collection", "path": "posts",
        "fields": [
            {"name": "title", "type": "string"},
            {"name": "tags", "type": "string", "list": true},
            {"name": "words", "type": "string", "list": true, "options": {"words": true}},
            {"name": "days", "type": "date", "list": true},
            {"name": "sizes", "type": "number", "list": {"max": 2}},
            {"name": "links", "type": "object", "list": true, "fields": [
                {"name": "label", "type": "string"},
                {"name": "tags", "type": "string", "list": true}
            ]},
            {"name": "seo", "type": "object", "fields": [
                {"name": "title", "type": "string"},
                {"name": "names", "type": "string", "list": true},
                {"name": "og", "type": "object", "fields": [{"name": "image", "type": "image"}]}
            ]},
            {"name": "draft", "type": "boolean"}
        ]
    }))
    .expect("a collection")
}

fn form(front: &str) -> Form {
    let content = format!("---\n{front}---\nBody\n");
    Form::frontmatter("/site/posts/a.md", &content, Some(posts()))
}

fn path(path: &str) -> Vec<PathSegment> {
    let segments = path.split('.').map(|part| match part.parse::<usize>() {
        Ok(index) => PathSegment::Index(index),
        Err(_) => PathSegment::Key(part.to_string()),
    });
    segments.collect()
}

fn row(form: &Form, name: &str) -> FieldRow {
    let config = SiteConfig::default();
    let rows = form.rows(&FormContext {
        config: &config,
        root: "/site",
        groups: &[],
        project: &ProjectType::Generic.into(),
        developer_mode: true,
        choices: None,
    });
    let mut rows = rows.into_iter();
    rows.find(|row| row.name == name).expect("a row")
}

/// The texts of a list's items.
fn items(form: &Form, name: &str) -> Vec<String> {
    let Control::List(list) = row(form, name).control else {
        panic!("{name} is a list")
    };
    let texts = list
        .items
        .into_iter()
        .map(|item| match item.row.unwrap().control {
            Control::Text { value, .. } | Control::Date { value, .. } => value,
            Control::Number { text, .. } => text,
            control => panic!("text, not {control:?}"),
        });
    texts.collect()
}

fn front(form: &Form) -> String {
    let content = form.content();
    let front = content.strip_prefix("---\n").expect("a fence");
    front.strip_suffix("---\nBody\n").expect("the body").into()
}

/// Every edit there is, at and in the value at `at`.
fn assert_refused(source: &str, at: &str) {
    let mut form = form(source);
    let key = at.split('.').next().unwrap();
    for at in [
        at.to_string(),
        format!("{at}.0"),
        format!("{at}.label"),
        format!("{at}.0.label"),
    ] {
        let at = path(&at);
        form.edit(&at, Some("x".into()));
        form.edit(&at, None);
        form.set_text(&at, "x");
        form.list_append(&at);
        form.list_append_value(&at, "x".into());
        form.list_move(&at, 0, 1);
        form.list_move(&at, 1, 0);
        form.list_remove(&at, 0);
    }
    assert_eq!(front(&form), source, "{at}");
    assert!(form.unsaved().is_empty(), "{source}");
    assert!(form.needs_raw(), "{source}");
    // The rest can still be edited, and leaves it as it is.
    form.set_bool(&path("draft"), true).expect("editable");
    assert_eq!(front(&form), format!("{source}draft: true\n"));
    assert!(form.value(&path(key)).is_some());
}

#[test]
fn what_has_another_shape_is_shown_and_never_written() {
    for (source, at, error) in [
        (
            "seo: text # why\n",
            "seo",
            Some("Must be a group of fields"),
        ),
        ("seo: [a,   b]\n", "seo", Some("Must be a group of fields")),
        ("links: text\n", "links", Some("Must be a list")),
        ("links:\n  label: One\n", "links", Some("Must be a list")),
        ("tags: {a: 1}\n", "tags", Some("Must be a list")),
        ("title: [a, b]\n", "title", Some("Must be text")),
        ("draft: {a: 1}\n", "draft", Some("Must be true or false")),
    ] {
        // `draft` is what `assert_refused` edits.
        if at != "draft" {
            assert_refused(source, at);
        }
        let form = form(source);
        let row = row(&form, at);
        let Control::Unsupported { value } = &row.control else {
            panic!("{source} is only shown, not {:?}", row.control)
        };
        assert!(!value.is_empty());
        assert_eq!(row.error.as_deref(), error, "{source}");
    }
}

#[test]
fn neither_is_what_is_inside_of_others() {
    assert_refused("seo:\n  title: A\n  names: {a: 1}\n", "seo.names");
    assert_refused("seo:\n  og: text\n", "seo.og");
    assert_refused("links:\n  - just text\n  - label: B\n", "links.0");
    assert_refused("links:\n  - label: A\n    tags: {a: 1}\n", "links.0.tags");
    assert_refused("tags:\n  - {a: 1}\n  - b\n", "tags.0");
}

/// Items of a list that don't fit are moved and removed whole, beside others.
#[test]
fn a_list_with_such_an_item_can_still_be_changed() {
    let mut form = form("links:\n  - just text # c\n  - label: B\n");
    form.list_append(&path("links")).expect("added");
    form.set_text(&path("links.2.label"), "C").expect("typed");
    form.list_move(&path("links"), 0, 1).expect("moved");
    let moved = "links:\n  - label: B\n  - just text # c\n  - label: \"C\"\n";
    assert_eq!(front(&form), moved);
    form.list_remove(&path("links"), 1).expect("removed");
    assert_eq!(front(&form), "links:\n  - label: B\n  - label: \"C\"\n");
    assert!(!form.needs_raw());
}

#[test]
fn one_value_is_a_list_of_it_until_it_is_changed() {
    let source = "tags: news   # one\nsizes: 007\ndays: 2024-02-01\n";
    let mut form = form(source);
    assert_eq!(items(&form, "tags"), ["news"]);
    assert_eq!(items(&form, "days"), ["2024-02-01"]);
    assert!(form.is_valid() && !form.needs_raw());
    form.set_text(&path("title"), "A").expect("typed");
    assert_eq!(front(&form), format!("{source}title: \"A\"\n"));
    // A new item has nothing to write yet.
    form.list_append(&path("tags")).expect("added");
    assert_eq!(items(&form, "tags"), ["news", ""]);
    assert_eq!(front(&form), format!("{source}title: \"A\"\n"));
    form.set_text(&path("tags.1"), "web").expect("typed");
    form.list_append_value(&path("days"), "2024-03-01".into())
        .expect("added");
    form.list_append_value(&path("sizes"), 2.into())
        .expect("added");
    assert_eq!(
        front(&form),
        "tags: [news, \"web\"]   # one\nsizes: [007, 2]\ndays: [2024-02-01, 2024-03-01]\ntitle: \"A\"\n"
    );
    form.list_move(&path("tags"), 1, 0).expect("moved");
    assert_eq!(items(&form, "tags"), ["web", "news"]);
}

#[test]
fn that_one_can_be_changed_cleared_and_removed() {
    let mut changed = form("tags: news\n");
    changed.set_text(&path("tags.0"), "web").expect("typed");
    assert_eq!(front(&changed), "tags: [\"web\"]\n");

    let mut cleared = form("tags: news\n");
    cleared.set_text(&path("tags.0"), "").expect("cleared");
    assert_eq!(items(&cleared, "tags"), [""]);
    cleared.set_text(&path("tags.0"), "a").expect("typed");
    assert_eq!(items(&cleared, "tags"), ["a"]);

    let mut removed = form("tags: news\ntitle: A\n");
    removed.list_remove(&path("tags"), 0).expect("removed");
    assert!(items(&removed, "tags").is_empty());
    assert!(!front(&removed).contains("news"));

    let mut nested = form("links:\n  - label: A\n    tags: x\n");
    nested
        .list_append_value(&path("links.0.tags"), "y".into())
        .expect("added");
    assert_eq!(
        front(&nested),
        "links:\n  - label: A\n    tags: [x, \"y\"]\n"
    );
}

/// A rejected item leaves the file as it was, and shows in its place.
#[test]
fn a_rejected_change_to_one_value_is_held() {
    let mut form = form("sizes: 5\n");
    form.set_text(&path("sizes.0"), "wide").expect("typed");
    assert_eq!(front(&form), "sizes: 5\n");
    assert_eq!(items(&form, "sizes"), ["wide"]);
    assert_eq!(form.unsaved()[0].key, "sizes.0");
    form.set_number(&path("sizes.0"), Some(6.0)).expect("typed");
    assert_eq!(front(&form), "sizes: [6]\n");
    assert!(form.unsaved().is_empty());
}

/// Jekyll takes `tags: a b` as two.
#[test]
fn words_are_items_where_the_site_reads_them_so() {
    let mut form = form("words: one  two\ntags: one two\n");
    assert_eq!(items(&form, "words"), ["one", "two"]);
    assert_eq!(items(&form, "tags"), ["one two"]);
    form.set_text(&path("words.1"), "three").expect("typed");
    assert_eq!(
        front(&form),
        "words:\n  - \"one\"\n  - \"three\"\ntags: one two\n"
    );
}

/// `null` and `""` have nothing that could be lost.
#[test]
fn nothing_is_not_a_value_of_another_shape() {
    for nothing in ["", " null", " \"\""] {
        let mut form = form(&format!("tags:{nothing}\nseo:{nothing}\nlinks:{nothing}\n"));
        assert!(!form.needs_raw());
        assert!(items(&form, "tags").is_empty());
        form.list_append_value(&path("tags"), "a".into())
            .expect("added");
        form.set_text(&path("seo.title"), "T").expect("typed");
        form.list_append(&path("links")).expect("added");
        form.set_text(&path("links.0.label"), "L").expect("typed");
        let values = Value::Object(form.values().clone());
        let expected = json!({"tags": ["a"], "seo": {"title": "T"}, "links": [{"label": "L"}]});
        assert_eq!(values, expected, "{nothing:?}");
        assert!(form.unsaved().is_empty(), "{nothing:?}");
    }
}

#[test]
fn the_same_goes_for_data_files_and_other_formats() {
    for (name, source, after) in [
        (
            "a.json",
            "{\n  \"one\": { \"tags\": \"x\", \"sizes\": 1.0, \"seo\": \"text\" }\n}\n",
            "{\n  \"one\": { \"tags\": [\"x\", \"y\"], \"sizes\": [1.0, 2], \"seo\": \"text\" }\n}\n",
        ),
        (
            "a.toml",
            "[one]\ntags = 'x' # c\nsizes = 0x0A\nseo = \"text\"\n",
            "[one]\ntags = ['x', \"y\"] # c\nsizes = [0x0A, 2]\nseo = \"text\"\n",
        ),
    ] {
        let mut entry = posts();
        let format = name.rsplit_once('.').unwrap().1;
        entry.data_file =
            Some(serde_json::from_value(json!({"format": format, "path": name})).unwrap());
        let group = data_group("/site", &entry, source).expect("entries");
        let at: DataEntryRef = group.files[0].data_entry.clone().expect("an entry");
        let mut form = Form::data(&format!("/site/{name}"), source, entry, at);
        form.set_text(&path("seo.title"), "T");
        assert_eq!(form.content(), source);
        form.list_append_value(&path("tags"), "y".into()).expect("added");
        form.list_append_value(&path("sizes"), 2.into()).expect("added");
        assert_eq!(form.content(), after);
    }
}

#[test]
fn component_props_follow_the_same_rule() {
    let values = json!({"tags": "x", "seo": "text", "links": {"label": "A"}});
    let values: Map<String, Value> = serde_json::from_value(values).unwrap();
    let mut form = Form::props("/site/a.mdx", posts().fields, values.clone());
    form.set_text(&path("title"), "T");
    assert_eq!(form.values()["tags"], "x");
    form.set_text(&path("seo.title"), "T");
    form.list_append(&path("links"));
    form.list_append_value(&path("tags"), "y".into());
    let after = json!({"tags": ["x", "y"], "seo": "text", "links": {"label": "A"}, "title": "T"});
    assert_eq!(Value::Object(form.values().clone()), after);
}

/// The way to the raw file is there before an item is opened.
#[test]
fn a_closed_item_that_is_only_shown_needs_the_raw_file() {
    let field = |field: Value| -> Collection {
        serde_json::from_value(json!({
            "name": "posts", "type": "collection", "path": "posts",
            "fields": [{"name": "title", "type": "string"}, field]
        }))
        .unwrap()
    };
    let needs = |entry: &Collection, front: &str| {
        let content = format!("---\n{front}---\n");
        let mut form = Form::frontmatter("/site/posts/a.md", &content, Some(entry.clone()));
        let before = form.needs_raw();
        form.set_text(&path("title"), "Changed").expect("editable");
        assert_eq!(form.needs_raw(), before);
        before
    };
    let blocks = field(json!({
        "name": "sections", "type": "object", "list": true, "options": {"blockKey": "type"},
        "fields": [{"name": "type", "type": "select", "options": {"values": ["hero"]}}]
    }));
    assert!(!needs(&blocks, "sections: [{type: hero}]\n"));
    assert!(needs(&blocks, "sections: [{type: hero}, {type: video}]\n"));
    let odd = field(json!({
        "name": "items", "type": "object", "list": true,
        "fields": [{"name": "deep", "type": "object", "fields": [
            {"name": "odd", "type": "unsupported"},
            {"name": "label", "type": "string"}
        ]}]
    }));
    // Without an item there's nothing of the kind.
    assert!(!needs(&odd, "items: []\n"));
    assert!(needs(&odd, "items: [{}]\n"));
    let hidden = field(json!({"name": "odd", "type": "unsupported", "hidden": true}));
    assert!(!needs(&hidden, "odd: [[1]]\n"));
}
