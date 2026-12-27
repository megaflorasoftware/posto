//! Fields for blocks, which `.posto` describes, in the form: they're those of a
//! union, and a block of a kind that isn't listed is kept as it is.

use posto_core::posto::config::{merge_posto_config, parse_posto_collection, PostoConfig};
use posto_core::project::detect::ProjectType;
use posto_core::{Collection, PathSegment, SiteConfig};
use posto_engine::file_groups::data_group;
use posto_engine::form::{Control, FieldAction, FieldRow, Form, FormContext, ListControl};
use serde_json::{json, Value};

fn collection(fields: Value) -> Collection {
    let doc = json!({ "path": "pages", "fields": fields }).to_string();
    let mut posto = PostoConfig::default();
    let settings = parse_posto_collection(&doc).expect("settings");
    posto.collections.insert("pages".into(), settings);
    let mut config = merge_posto_config(&SiteConfig::default(), Some(&posto));
    config.content.remove(0)
}

fn pages() -> Collection {
    let blocks = json!({
        "hero": { "label": "Hero", "fields": {
            "title": { "type": "string", "required": true },
            "align": { "type": "select", "options": { "values": ["left", "right"] }, "default": "left" },
            "image": { "type": "image" } } },
        "quote": { "fields": {
            "body": { "type": "text", "required": true },
            "title": { "type": "number" },
            "day": { "type": "date" } } },
        "plain": {}
    });
    collection(json!({
        "title": { "type": "string" },
        "sections": { "type": "block", "list": true, "blocks": blocks },
        "banner": { "type": "block", "blockKey": "kind", "blocks": blocks }
    }))
}

fn form(front: &str) -> Form {
    Form::frontmatter(
        "/site/pages/a.md",
        &format!("---\n{front}---\nBody\n"),
        Some(pages()),
    )
}

fn path(path: &[&str]) -> Vec<PathSegment> {
    let segments = path.iter().map(|part| match part.parse::<usize>() {
        Ok(index) => PathSegment::Index(index),
        Err(_) => PathSegment::Key(part.to_string()),
    });
    segments.collect()
}

fn rows(form: &Form) -> Vec<FieldRow> {
    let config = SiteConfig::default();
    form.rows(&FormContext {
        config: &config,
        root: "/site",
        groups: &[],
        project: &ProjectType::Generic.into(),
        developer_mode: true,
        choices: None,
    })
}

fn sections(form: &Form) -> ListControl {
    match rows(form).swap_remove(1).control {
        Control::List(list) => list,
        control => panic!("a list, not {control:?}"),
    }
}

/// The names of an open block's fields.
fn names(row: &FieldRow) -> Vec<&str> {
    match &row.control {
        Control::Object { children } => children.iter().map(|row| row.name.as_str()).collect(),
        control => panic!("an object, not {control:?}"),
    }
}

/// The frontmatter after an edit.
fn front(form: &Form) -> String {
    let content = form.content();
    let front = content.strip_prefix("---\n").expect("a fence");
    front
        .strip_suffix("---\nBody\n")
        .expect("the body")
        .to_string()
}

/// The same without the quotes that Posto puts around text.
fn written(form: &Form) -> String {
    front(form).replace('"', "")
}

#[test]
fn blocks_are_added_reordered_and_changed_in_kind() {
    let mut form = form("title: A\n");
    form.list_append(&path(&["sections"])).expect("added");
    // It starts as the first kind, with what that needs.
    let hero = "  - type: hero\n    title: \n    align: left\n";
    assert_eq!(written(&form), format!("title: A\nsections:\n{hero}"));
    let list = sections(&form);
    assert!(list.items[0].expanded);
    let row = list.items[0].row.as_ref().expect("open");
    assert_eq!(names(row), ["type", "title", "align", "image"]);
    assert_eq!(list.items[0].summary, "Hero: left");

    // Nothing was typed in it yet, so it's one of another kind altogether.
    let kind = path(&["sections", "0", "type"]);
    form.set_choice(&kind, Some("quote")).expect("changed");
    let quote = "  - type: quote\n    body: \n";
    assert_eq!(written(&form), format!("title: A\nsections:\n{quote}"));
    let list = sections(&form);
    let row = list.items[0].row.as_ref().expect("open");
    assert_eq!(names(row), ["type", "body", "title", "day"]);
    assert!(form.is_valid());

    form.set_text(&path(&["sections", "0", "body"]), "Said")
        .expect("typed");
    form.list_append(&path(&["sections"])).expect("added");
    form.set_text(&path(&["sections", "1", "title"]), "Hi")
        .expect("typed");
    let summaries = |form: &Form| -> Vec<String> {
        let items = sections(form).items.into_iter();
        items.map(|item| item.summary).collect()
    };
    assert_eq!(summaries(&form), ["quote: Said", "Hero: Hi"]);
    form.list_move(&path(&["sections"]), 1, 0).expect("moved");
    assert_eq!(summaries(&form), ["Hero: Hi", "quote: Said"]);
    assert_eq!(
        written(&form),
        "title: A\nsections:\n  - type: hero\n    title: Hi\n    align: left\n  \
         - type: quote\n    body: Said\n"
    );
    form.list_remove(&path(&["sections"]), 0).expect("removed");
    assert_eq!(summaries(&form), ["quote: Said"]);
}

/// What's typed stays in the file, and is back with the kind it was for.
#[test]
fn changing_the_kind_of_a_block_drops_nothing() {
    let typed = "sections:\n  - type: hero # first\n    title: Hi\n    extra: 1\n";
    let mut form = form(typed);
    let kind = path(&["sections", "0", "type"]);
    form.set_choice(&kind, Some("quote")).expect("changed");
    assert_eq!(written(&form), typed.replace("hero", "quote"));
    // The same name is a number here, and what's there is no number.
    assert!(form.errors().get("sections.0.title").is_some());
    assert!(form.errors().get("sections.0.body").is_some());
    form.set_choice(&kind, Some("hero")).expect("changed back");
    assert_eq!(written(&form), typed);
    assert!(form.is_valid());
}

#[test]
fn a_single_block_starts_with_the_kind_that_is_chosen() {
    let mut form = form("title: A\n");
    let Control::Object { children } = &rows(&form)[2].control else {
        panic!("an object")
    };
    assert_eq!(children.len(), 1, "only its kind, while there's none");
    form.set_choice(&path(&["banner", "kind"]), Some("quote"))
        .expect("chosen");
    assert_eq!(
        written(&form),
        "title: A\nbanner:\n  kind: quote\n  body: \n"
    );
    form.set_choice(&path(&["banner", "kind"]), Some("hero"))
        .expect("chosen");
    let hero = "title: A\nbanner:\n  kind: hero\n  title: \n  align: left\n";
    assert_eq!(written(&form), hero);
    // Which kind it is was a choice, so clearing the rest doesn't undo it.
    form.set_text(&path(&["banner", "title"]), "A")
        .expect("typed");
    form.set_text(&path(&["banner", "title"]), "")
        .expect("cleared");
    assert_eq!(written(&form), hero);
    // A block's fields have no templates, unlike those beside it.
    fn has_template(row: &FieldRow) -> bool {
        let inside = match &row.control {
            Control::Object { children } => children.iter().any(has_template),
            _ => false,
        };
        let is_template = |action: &FieldAction| matches!(action, FieldAction::Template { .. });
        inside || row.actions.iter().any(is_template)
    }
    let rows = rows(&form);
    let Control::Object { children } = &rows[2].control else {
        panic!("an object")
    };
    assert!(has_template(&rows[0]) && !children.iter().any(has_template));
}

/// Nobody knows what's in them, so they're shown, moved and removed as they are.
#[test]
fn blocks_of_other_kinds_are_kept_byte_for_byte() {
    let video = "  - type: video   # not in .posto\n    url:   'https://a.com/x'\n    \
                 title: [1,   2]\n    <<: {a: 1}\n";
    let other = "  - type: hero\n    title: A\n";
    let source = format!("sections:\n{video}{other}  - just text\n  - title: No kind\n");
    let mut form = form(&source);
    let list = sections(&form);
    let summaries: Vec<_> = list
        .items
        .iter()
        .map(|item| item.summary.as_str())
        .collect();
    assert_eq!(summaries, ["video", "Hero: A", "Item 3", "Item 4"]);

    for index in 0..4 {
        form.set_item_expanded(&path(&["sections"]), index, true);
    }
    let list = sections(&form);
    let shown = |index: usize| list.items[index].row.as_ref().expect("open");
    let Control::Unsupported { value } = &shown(0).control else {
        panic!("only shown")
    };
    assert!(value.contains("https://a.com/x"), "{value}");
    assert!(matches!(shown(2).control, Control::Unsupported { .. }));
    // One that doesn't say its kind can still get one.
    assert_eq!(names(shown(3)), ["type"]);
    // What a block of another kind holds is nothing to have the user fix.
    let errors: Vec<_> = form
        .errors()
        .iter()
        .map(|(key, _)| key.to_string())
        .collect();
    assert_eq!(errors, ["sections.2", "sections.3.type"]);

    for at in [
        &["sections", "0", "type"][..],
        &["sections", "0", "url"],
        &["sections", "0", "title", "0"],
        &["sections", "0"],
        &["sections", "2"],
        &["sections", "2", "type"],
    ] {
        let at = path(at);
        assert_eq!(form.set_text(&at, "hero"), None, "{at:?}");
        assert_eq!(form.edit(&at, None), None, "{at:?}");
        assert_eq!(form.list_append_value(&at, "x".into()), None, "{at:?}");
        assert_eq!(form.list_remove(&at, 0), None, "{at:?}");
        assert_eq!(form.list_move(&at, 0, 1), None, "{at:?}");
    }
    assert_eq!(front(&form), source);

    form.set_text(&path(&["sections", "1", "title"]), "B")
        .expect("typed");
    form.list_append(&path(&["sections"])).expect("added");
    form.list_move(&path(&["sections"]), 0, 1).expect("moved");
    let after = front(&form);
    assert!(after.contains(video), "{after}");
    assert!(after.contains("  - just text\n"), "{after}");
    form.set_choice(&path(&["sections", "3", "type"]), Some("quote"))
        .expect("a kind");
    assert!(front(&form).contains("title: No kind\n"));
    form.list_remove(&path(&["sections"]), 1).expect("removed");
    assert!(!front(&form).contains("video"));
}

/// A list that isn't one can't be added to without losing what's there.
#[test]
fn what_is_no_list_is_not_written_over() {
    for source in ["sections: text\n", "sections:\n  type: hero\n  title: A\n"] {
        let mut form = form(source);
        form.list_append(&path(&["sections"]));
        assert_eq!(front(&form), source);
        let shown = &rows(&form)[1].control;
        assert!(matches!(shown, Control::Unsupported { value } if !value.is_empty()));
    }
}

/// `day` is text in one kind and a date in the other.
#[test]
fn a_shared_name_is_written_as_its_own_kind_has_it() {
    let field = |kind: &str| json!({ "day": { "type": kind, "default": "2024-01-02" } });
    let blocks =
        json!({ "note": { "fields": field("string") }, "event": { "fields": field("date") } });
    let entry = collection(json!({ "list": { "type": "block", "list": true, "blocks": blocks } }));
    let mut form = Form::frontmatter("/site/pages/a.md", "---\nlist: []\n---\n", Some(entry));
    form.list_append(&path(&["list"])).expect("added");
    assert!(
        form.content().contains("day: \"2024-01-02\""),
        "{}",
        form.content()
    );
    form.set_choice(&path(&["list", "0", "type"]), Some("event"))
        .expect("changed");
    assert!(
        form.content().contains("day: 2024-01-02"),
        "{}",
        form.content()
    );
}

#[test]
fn data_files_have_blocks_too() {
    for (name, source, expected) in [
        (
            "a.yaml",
            "- id: one\n  sections: []\n",
            "- id: one\n  sections: [ { type: \"quote\", body: \"\" } ]\n",
        ),
        (
            "a.json",
            "[\n  { \"id\": \"one\", \"sections\": [] }\n]\n",
            "[\n  { \"id\": \"one\", \"sections\": [\n    {\n      \"type\": \"quote\",\n      \"body\": \"\"\n    }\n  ] }\n]\n",
        ),
    ] {
        let format = if name.ends_with("json") { "json" } else { "yaml" };
        let mut entry = pages();
        entry.data_file = Some(serde_json::from_value(json!({ "format": format, "path": name })).unwrap());
        let group = data_group("/site", &entry, source).expect("entries");
        let at = group.files[0].data_entry.clone().expect("an entry");
        let mut form = Form::data(&format!("/site/{name}"), source, entry, at);
        assert_eq!(form.notice(), None);
        form.list_append(&path(&["sections"])).expect("added");
        form.set_choice(&path(&["sections", "0", "type"]), Some("quote")).expect("changed");
        assert_eq!(form.content(), expected);
    }
}
