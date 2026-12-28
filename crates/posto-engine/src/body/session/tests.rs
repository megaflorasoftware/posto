use super::*;
use posto_core::project::detect::ProjectType;

struct Site {
    dir: tempfile::TempDir,
}

impl Site {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let site = Self { dir };
        site.write("astro.config.mjs", "export default {}");
        site.write(
            "src/components/Card.astro",
            "---\ntype Props = { title: string; wide?: boolean };\n---\n<slot />",
        );
        site.write("src/components/List.astro", "<slot />");
        site
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn open(&self, body: &str) -> BodySession {
        use posto_backend::paths::PathExt as _;
        let root = self.dir.path().to_text();
        let context = BodyContext {
            path: format!("{root}/src/pages/index.mdx"),
            root,
            project: ProjectType::Astro.into(),
            config: SiteConfig::default(),
            collection: None,
            values: Map::new(),
        };
        let mut session = BodySession::new(context, body);
        let read = session.reading(true).read();
        session.set_surroundings(read);
        session
    }
}

const IMPORTS: &str = "import Card from '../components/Card.astro';\nimport List from '../components/List.astro';\n\n";

fn ask(session: &mut BodySession, request: Value) -> Update {
    let request = serde_json::from_value(request).unwrap();
    match session.handle(request).unwrap() {
        Answer::Update(update) => *update,
        other => panic!("{other:?}"),
    }
}

fn body(session: &mut BodySession) -> String {
    match session.handle(Request::Body).unwrap() {
        Answer::Body { body } => body,
        other => panic!("{other:?}"),
    }
}

use serde_json::json;

#[test]
fn an_edit_brings_only_the_block_it_is_in() {
    let mut session = Site::new().open("One\n\nTwo\n\nThree\n");
    let all = ask(&mut session, json!({"op": "draw"})).blocks.unwrap();
    assert_eq!((all.from, all.to), (0, 0));
    let update = ask(
        &mut session,
        json!({"op": "insert", "range": [9, 9], "text": "!", "typed": true}),
    );
    let patch = update.blocks.unwrap();
    assert_eq!((patch.from, patch.to, patch.with.len()), (1, 2, 1));
    assert_eq!(patch.with[0].runs[0].text, "Two!");
    assert!(update.edited && update.can_undo);
    assert_eq!(body(&mut session), "One\n\nTwo!\n\nThree\n");
    // Its own text coming back changes nothing.
    let back = ask(
        &mut session,
        json!({"op": "setBody", "body": "One\n\nTwo!\n\nThree\n"}),
    );
    assert!(back.blocks.is_none() && back.can_undo);
}

#[test]
fn what_is_typed_becomes_formatting_and_keys_delete() {
    let mut session = Site::new().open("");
    for text in ["#", " ", "H", "é"] {
        ask(
            &mut session,
            json!({"op": "insert", "text": text, "typed": true}),
        );
    }
    ask(&mut session, json!({"op": "key", "key": "Backspace"}));
    let update = ask(&mut session, json!({"op": "draw"}));
    let block = &update.blocks.unwrap().with[0];
    assert_eq!((block.kind, block.level), (BlockKind::Heading, Some(1)));
    assert_eq!(block.runs[0].text, "H");
    assert_eq!(update.active.heading, Some(1));
}

#[test]
fn composed_text_stays_one_step_until_it_ends() {
    let mut session = Site::new().open("");
    for text in ["に", "にほ", "日本"] {
        let end = text.len();
        ask(
            &mut session,
            json!({"op": "compose", "text": text, "selected": [end, end]}),
        );
    }
    let update = ask(&mut session, json!({"op": "endComposing"}));
    assert_eq!(update.composing, None);
    assert_eq!(body(&mut session).trim(), "日本");
    ask(&mut session, json!({"op": "key", "key": "Mod-z"}));
    assert_eq!(body(&mut session).trim(), "");
}

fn compose(session: &mut BodySession, text: &str) -> Update {
    let selected = [text.len(), text.len()];
    ask(
        session,
        json!({"op": "compose", "text": text, "selected": selected}),
    )
}

fn caret(session: &mut BodySession, place: usize) {
    ask(
        session,
        json!({"op": "select", "anchor": place, "head": place}),
    );
}

#[test]
fn text_takes_the_place_of_what_was_composed() {
    let mut session = Site::new().open("x\n");
    caret(&mut session, 2);
    compose(&mut session, "\u{b4}");
    let typed = json!({"op": "insert", "text": "\u{e9}", "typed": true});
    assert_eq!(ask(&mut session, typed).composing, None);
    assert_eq!(body(&mut session), "x\u{e9}\n");
}

#[test]
fn formatting_goes_on_while_text_is_composed() {
    let mut session = Site::new().open("x\n");
    caret(&mut session, 2);
    compose(&mut session, "\u{306b}");
    let bold = ask(&mut session, json!({"op": "key", "key": "Mod-b"}));
    assert!(bold.composing.is_some());
    compose(&mut session, "\u{306b}\u{307b}");
    let written = body(&mut session);
    assert_eq!(written.matches('\u{306b}').count(), 1, "{written}");
}

#[test]
fn typing_never_replaces_a_page_of_components() {
    for page in [
        "<Card title=\"a\" />\n\n<Card title=\"b\" />\n",
        "![a](a.png)\n",
    ] {
        let mut session = Site::new().open(page);
        let drawn = ask(&mut session, json!({"op": "draw"}));
        assert!(!drawn.can_undo);
        let typed = json!({"op": "insert", "text": "x", "typed": true});
        ask(&mut session, typed);
        let written = body(&mut session);
        assert!(
            written.contains('x') && written.contains(page.trim()),
            "{written}"
        );
    }
}

#[test]
fn a_caret_elsewhere_ends_composing() {
    let mut session = Site::new().open("one two\n");
    caret(&mut session, 5);
    compose(&mut session, "nihao");
    caret(&mut session, 1);
    ask(
        &mut session,
        json!({"op": "insert", "text": "X", "typed": true}),
    );
    assert_eq!(body(&mut session), "Xone nihaotwo\n");
}

#[test]
fn another_edit_ends_composing() {
    let mut session = Site::new().open("one two\n\nlast\n");
    caret(&mut session, 8);
    compose(&mut session, "nihao");
    let list = json!({"op": "run", "commands": [{"name": "toggleBulletList"}]});
    assert_eq!(ask(&mut session, list).composing, None);
    compose(&mut session, "!");
    assert_eq!(body(&mut session), "- one twonihao!\n\nlast\n");
}

#[test]
fn props_that_cannot_be_read_are_only_shown() {
    let mut session = Site::new().open(&format!("{IMPORTS}<Card title=x />\n"));
    let drawn = ask(&mut session, json!({"op": "draw"})).blocks.unwrap();
    let id = drawn.with[0].id.unwrap();
    match session.handle(Request::Form { id }).unwrap() {
        Answer::Form(form) => assert!(form.fixed && form.source.as_deref() == Some("title=x")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn undo_brings_a_component_back_with_its_import() {
    let page = format!("{IMPORTS}One\n\n<Card title=\"a\" />\n\n<List />\n");
    let mut session = Site::new().open(&page);
    let drawn = ask(&mut session, json!({"op": "draw"})).blocks.unwrap();
    let id = drawn.with[1].id.unwrap();
    ask(
        &mut session,
        json!({"op": "act", "id": id, "act": "delete"}),
    );
    // Someone else changes how the imports are written.
    let theirs = body(&mut session).replace('\'', "\"");
    ask(&mut session, json!({"op": "setBody", "body": theirs}));
    assert_eq!(body(&mut session), theirs);
    ask(&mut session, json!({"op": "key", "key": "Mod-z"}));
    let undone = body(&mut session);
    assert!(undone.contains("<Card") && undone.contains("import Card"));
}

#[test]
fn updates_are_numbered_in_the_order_they_were_made() {
    let mut session = Site::new().open("One\n\nTwo\n");
    let read = session.reading(true).read();
    session.set_surroundings(read);
    let refreshed = ask(&mut session, json!({"op": "refresh"}));
    let typed = ask(&mut session, json!({"op": "key", "key": "Enter"}));
    let drawn = ask(&mut session, json!({"op": "draw"}));
    assert_eq!(typed.version, refreshed.version + 1);
    assert_eq!(drawn.version, typed.version + 1);
    let all = drawn.blocks.unwrap();
    assert_eq!((all.from, all.to, all.with.len()), (0, 0, 3));
}

#[test]
fn components_say_what_they_are_and_are_edited_by_their_props() {
    let text = format!("{IMPORTS}<List>\n  <Card title=\"First\" wide />\n  <Card title=\"Second\">Words</Card>\n</List>\n");
    let mut session = Site::new().open(&text);
    let update = ask(&mut session, json!({"op": "draw"}));
    assert!(!update.unread);
    let blocks = update.blocks.unwrap().with;
    let list = blocks[0].component.as_ref().unwrap();
    assert!(list.container && list.named);
    let cards: Vec<_> = list.slots[0].children.iter().collect();
    let first = cards[0].component.as_ref().unwrap();
    assert_eq!(first.label.as_deref(), Some("First"));
    assert_eq!(first.values, "wide on");
    assert!(!first.named && !first.container && first.has_props);

    let id = cards[0].id.unwrap();
    let Answer::Form(form) = session.handle(Request::Form { id }).unwrap() else {
        panic!("no form");
    };
    assert_eq!(form.values["title"], "First");
    assert_eq!((form.required, form.unknown), (vec!["title".into()], None));
    let values = json!({"title": "Changed", "wide": true});
    ask(
        &mut session,
        json!({"op": "setForm", "id": id, "values": values}),
    );
    let saved = body(&mut session);
    assert_eq!(saved, text.replace("First", "Changed"));
}

#[test]
fn a_component_is_inserted_with_a_slash_and_imported() {
    let mut session = Site::new().open("Some text\n");
    ask(
        &mut session,
        json!({"op": "select", "anchor": 10, "head": 10}),
    );
    let mut update = None;
    for text in [" ", "/", "c", "a", "r"] {
        let request = json!({"op": "insert", "text": text, "typed": true});
        update = Some(ask(&mut session, request));
    }
    let found = update.unwrap().slash.unwrap();
    assert_eq!(found[0].label, "Card");
    let update = ask(&mut session, json!({"op": "pick", "index": found[0].index}));
    assert!(update.unread && update.slash.is_none());
    assert!(matches!(update.events[..], [Event::Added { .. }]));
    let saved = body(&mut session);
    assert!(
        saved.starts_with("import Card from") && saved.contains("Some text\n\n<Card"),
        "{saved}"
    );
}

#[test]
fn a_component_moves_to_the_places_that_take_it() {
    let text = format!(
        "{IMPORTS}<Card title=\"A\" />\n\n<List>\n  <Card title=\"B\" />\n</List>\n\nEnd\n"
    );
    let mut session = Site::new().open(&text);
    let blocks = ask(&mut session, json!({"op": "draw"}))
        .blocks
        .unwrap()
        .with;
    let id = blocks[0].id.unwrap();
    let Answer::Places { places } = session.handle(Request::Places { id }).unwrap() else {
        panic!("no places");
    };
    let slot = &blocks[1].component.as_ref().unwrap().slots[0];
    let inside = blocks[0].size + slot.at + 1;
    assert!(
        places.contains(&inside) && !places.contains(&0),
        "{places:?}"
    );
    let update = ask(&mut session, json!({"op": "move", "id": id, "to": inside}));
    assert_eq!(update.events, [Event::Moved { id }]);
    let saved = body(&mut session);
    let at = |text: &str| saved.find(text).unwrap();
    assert!(
        at("<List>") < at("\"A\"") && at("\"A\"") < at("\"B\""),
        "{saved}"
    );
    ask(&mut session, json!({"op": "key", "key": "Mod-z"}));
    assert_eq!(body(&mut session), text);
}

#[test]
fn a_component_among_text_has_a_form_too() {
    let mut session =
        Site::new().open(&format!("{IMPORTS}See <Card title=\"x\">it</Card> here.\n"));
    let blocks = ask(&mut session, json!({"op": "draw"}))
        .blocks
        .unwrap()
        .with;
    let chip = blocks[0]
        .runs
        .iter()
        .find_map(|run| run.chip.as_ref())
        .unwrap();
    assert_eq!(
        (chip.kind, chip.label.as_str()),
        (ChipKind::Component, "Card")
    );
    let Answer::Form(form) = session.handle(Request::Form { id: chip.id }).unwrap() else {
        panic!("no form");
    };
    assert_eq!(form.slots, [(None, "it".to_string())]);
    let id = chip.id;
    let slots = json!([[null, "them"]]);
    ask(
        &mut session,
        json!({"op": "setForm", "id": id, "values": {"title": "y"}, "slots": slots}),
    );
    let saved = body(&mut session);
    assert!(
        saved.contains("See <Card title=\"y\">them</Card> here."),
        "{saved}"
    );
}

#[test]
fn an_app_that_follows_the_updates_has_the_page_as_it_is() {
    let text = format!("{IMPORTS}One\n\n<Card title=\"A\" />\n\nTwo\n");
    let mut session = Site::new().open(&text);
    let mut shown: Vec<Block> = Vec::new();
    let mut follow = |update: Update| {
        if let Some(Patch { from, to, with }) = update.blocks {
            shown.splice(from..to, with);
        }
        shown.clone()
    };
    assert_eq!(follow(ask(&mut session, json!({"op": "draw"}))).len(), 3);
    // What's around it is read again, which changes how everything looks.
    let read = session.reading(true).read();
    session.set_surroundings(read);
    assert_eq!(follow(ask(&mut session, json!({"op": "refresh"}))).len(), 3);
    let read = session
        .set_context(BodyContext::clone(&session.context))
        .read();
    session.set_surroundings(read);
    assert_eq!(follow(ask(&mut session, json!({"op": "refresh"}))).len(), 3);
    follow(ask(
        &mut session,
        json!({"op": "select", "anchor": 4, "head": 4}),
    ));
    let shown = follow(ask(&mut session, json!({"op": "key", "key": "Enter"})));
    assert_eq!(shown.len(), 4);
    assert!(ask(&mut session, json!({"op": "refresh"})).blocks.is_none());
    let all = ask(&mut session, json!({"op": "draw"})).blocks.unwrap();
    assert_eq!(shown, all.with);
}

#[test]
fn an_edit_below_an_added_component_can_be_undone() {
    let site = Site::new();
    site.write("src/components/Bare.astro", "---\n---\n<hr />");
    let page = format!("{IMPORTS}One\n\n<Card title=\"a\" />\n");
    let mut session = site.open(&page);
    let drawn = ask(&mut session, json!({"op": "draw"})).blocks.unwrap();
    let id = drawn.with[1].id.unwrap();
    ask(
        &mut session,
        json!({"op": "setForm", "id": id, "values": {"title": "b"}}),
    );
    let bare = json!({"name": "Bare", "path": format!("{}/src/components/Bare.astro", session.context.root), "export": "default"});
    ask(
        &mut session,
        json!({"op": "add", "place": {"id": id, "spot": "above"}, "component": bare}),
    );
    // Its source says that it holds nothing, so it's written without room for that.
    let read = session.reading(true).read();
    session.set_surroundings(read);
    for _ in 0..2 {
        ask(&mut session, json!({"op": "key", "key": "Mod-z"}));
    }
    assert_eq!(body(&mut session), page);
}

#[test]
fn a_picture_stays_one_with_any_alt_text() {
    for alt in ["a\n\nb", "x\n- y"] {
        let site = Site::new();
        let mut session = site.open("- ![a](a.png)\n");
        let drawn = ask(&mut session, json!({"op": "draw"})).blocks.unwrap();
        let item = &drawn.with[0].children[0].children;
        let id = item.iter().find_map(|block| block.id).unwrap();
        let image = json!({"op": "setImage", "id": id, "src": "a.png", "alt": alt});
        ask(&mut session, image);
        let written = body(&mut session);
        assert_eq!(written.lines().count(), 1, "{written}");
    }
}

#[test]
fn pictures_outside_of_the_site_are_not_shown() {
    let session = Site::new().open("![a](a.png)\n");
    assert!(session.image_path("a.png").is_some());
    assert_eq!(session.image_path("../../../secret.png"), None);
}

#[test]
fn values_keep_the_order_they_had() {
    let site = Site::new();
    site.write(
        "src/components/Go.astro",
        "---\ntype Props = { to: { label: string; href: string; blank?: boolean } };\n---\n",
    );
    let mut session = site.open(
        "import Go from '../components/Go.astro';\n\n<Go to={{ label: \"Go\", href: \"/a\" }} />\n",
    );
    let drawn = ask(&mut session, json!({"op": "draw"})).blocks.unwrap();
    let id = drawn.with[0].id.unwrap();
    let values = json!({"to": {"blank": true, "href": "/b", "label": "Go"}});
    ask(
        &mut session,
        json!({"op": "setForm", "id": id, "values": values}),
    );
    let written = body(&mut session);
    let at = |key: &str| {
        let found = written.find(key);
        found.unwrap_or_else(|| panic!("{written}"))
    };
    assert!(at("label") < at("href") && at("href") < at("blank"));
}

#[test]
fn a_body_from_elsewhere_has_other_components() {
    let mut session = Site::new().open("<Card title=\"a\" />\n\n<Card title=\"b\" />\n");
    let ids = |update: Update| -> Vec<_> {
        let blocks = update.blocks.unwrap().with;
        blocks.iter().filter_map(|block| block.id).collect()
    };
    let before = ids(ask(&mut session, json!({"op": "draw"})));
    let theirs = json!({"op": "setBody", "body": "<Card title=\"b\" />\n\n<Card title=\"c\" />\n"});
    let after = ids(ask(&mut session, theirs));
    assert!(after.iter().all(|id| !before.contains(id)));
}
