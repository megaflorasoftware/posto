//! Saving changes what was edited and leaves the rest of the file alone.

use posto_core::shortcodes::Content;
use posto_core::{ComponentSyntax, TemplateSyntax};
use posto_richtext::commands::media::body_node_move_transaction;
use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::{clear_component_raw, parse, serialize_with, BodySyntax};
use posto_richtext::model::Node;
use posto_richtext::state::{EditorConfig, EditorState};
use proptest::prelude::*;
use std::sync::Arc;

struct Editor {
    body: LoadedBody,
    state: EditorState,
}

impl Editor {
    fn open(markdown: &str, syntax: &BodySyntax) -> Self {
        let body = LoadedBody::load(markdown, syntax);
        let config = EditorConfig {
            syntax: syntax.clone(),
            ..EditorConfig::default()
        };
        let state = EditorState::new(body.doc.clone(), config);
        Self { body, state }
    }

    /// Where `text` is in the document.
    fn position(&self, text: &str) -> usize {
        let mut found = None;
        let doc = &self.state.doc;
        doc.nodes_between(0, doc.content_size(), |node, at, _, _| {
            if let Some(index) = node.text.as_deref().and_then(|own| own.find(text)) {
                found.get_or_insert(at + index);
            }
            true
        });
        found.unwrap_or_else(|| panic!("{text:?} isn't in the document"))
    }

    fn replace(&mut self, text: &str, with: &str) -> &mut Self {
        let from = self.position(text);
        let mut tr = self.state.tr();
        tr.insert_text(with, Some((from, from + text.len())))
            .unwrap();
        self.state = self.state.apply(tr);
        self
    }

    fn set_blocks(&mut self, change: impl Fn(&mut Vec<Arc<Node>>)) -> &mut Self {
        let mut doc = Node::clone(&self.state.doc);
        change(&mut doc.content);
        self.state = self.state.reset_doc(Arc::new(doc));
        self
    }

    fn save(&mut self) -> String {
        self.body.compose(&self.state.doc.clone())
    }
}

#[track_caller]
fn edit(markdown: &str, text: &str, with: &str, expected: &str) {
    for syntax in [&BodySyntax::MARKDOWN, &BodySyntax::MDX] {
        let saved = Editor::open(markdown, syntax).replace(text, with).save();
        assert_eq!(saved, expected);
    }
}

/// Only the edited word changes.
#[track_caller]
fn keeps_around(markdown: &str) {
    assert!(markdown.matches("EDIT").count() == 1);
    edit(
        markdown,
        "EDIT",
        "edited",
        &markdown.replace("EDIT", "edited"),
    );
}

#[test]
fn blocks_that_were_not_edited() {
    keeps_around("Title\n=====\ntext\n\n\n\n* a\n\n* b\n+ c\n\n1) one\n2) two\n\n***\n\nEDIT\n");
    keeps_around("# A #\nEDIT\n\n~~~js\na\n~~~\n\n    code\n\nb  \nc\\\nd __e__ _f_ &amp; \\& https://a.b\n\n");
    keeps_around("\n\nEDIT\n\n[a]: /b 'c'\n[a]: /d\n\nSee [a] and [b][a].\n\n[e]: </f g>");
    keeps_around("| a |\n|---|\n| b |\n\nEDIT after");
    keeps_around("<div>\n\n*a*\n\n</div>\n\nEDIT\n\n</section>\n\n<br>\n");
}

#[test]
fn the_rest_of_an_edited_block() {
    keeps_around("* a\n\n* b EDIT\n\n  __c__ [d][e]\n\n[e]: /f");
    keeps_around(
        "Some \\[text\\] at https://a.b/c_d, <https://e.f>, _EDIT_ &amp; more\\\nof *it*.",
    );
    keeps_around("> [!NOTE]\n> a EDIT\n> \\(x\\)\n\nb");
    keeps_around("a \\[b\\] EDIT \n\nc \n");
    keeps_around("Setext EDIT\n---\nb");
    keeps_around("1) a\n1) EDIT\n   * b\n1) c");
}

#[test]
fn several_edits() {
    let markdown = "* a\n* b\n\nOne __two__ three\n\n+ c\n\nfour\nfive\n";
    let mut editor = Editor::open(markdown, &BodySyntax::MARKDOWN);
    editor
        .replace("a", "ax")
        .replace("One", "1")
        .replace("three", "3")
        .replace("five", "5");
    assert_eq!(
        editor.save(),
        "* ax\n* b\n\n1 __two__ 3\n\n+ c\n\nfour\n5\n"
    );
    // Back to what it was.
    editor
        .replace("ax", "a")
        .replace("1", "One")
        .replace("3", "three")
        .replace("5", "five");
    assert_eq!(editor.save(), markdown);
}

#[test]
fn undo_restores_the_file() {
    let markdown = "* a\n\n__b__\n";
    let mut editor = Editor::open(markdown, &BodySyntax::MARKDOWN);
    editor.replace("b", "c");
    assert_eq!(editor.save(), "* a\n\n__c__\n");
    let undo = posto_richtext::history::undo(&editor.state).unwrap();
    editor.state = editor.state.apply(undo);
    assert_eq!(editor.save(), markdown);
}

#[test]
fn moved_removed_and_added_blocks() {
    let markdown = "# A\ntext\n\n* one\n\n[r]: /u\n\n__two__ [x][r]\n\n\n\nthree\n";
    let change = |change: &dyn Fn(&mut Vec<Arc<Node>>)| {
        Editor::open(markdown, &BodySyntax::MARKDOWN)
            .set_blocks(change)
            .save()
    };
    assert_eq!(change(&|_| {}), markdown);
    assert_eq!(
        change(&|blocks| drop(blocks.remove(2))),
        "# A\ntext\n\n[r]: /u\n\n__two__ [x][r]\n\n\n\nthree\n"
    );
    assert_eq!(
        change(&|blocks| blocks.swap(2, 3)),
        "# A\ntext\n\n__two__ [x][r]\n\n* one\n\n[r]: /u\n\n\n\nthree\n"
    );
    assert_eq!(
        change(&|blocks| blocks.insert(1, blocks[3].clone())),
        "# A\n\n__two__ [x][r]\n\ntext\n\n* one\n\n[r]: /u\n\n__two__ [x][r]\n\n\n\nthree\n"
    );
    assert_eq!(change(&|blocks| blocks.truncate(1)), "# A\n\n[r]: /u\n");
    assert_eq!(change(&|blocks| blocks.clear()), "");
}

/// However a component is written, moving it to another place among the others
/// in its container is all that changes.
#[test]
fn a_component_moved_in_its_container_keeps_its_source() {
    let first = "<Item name=\"One\">\nFirst.\n</Item>";
    let second = "<Item\n  name=\"Two\"\n  roles={[\n    { title: 'Fellow' },\n  ]}\n>\n  Second,\n  on two lines.\n\n[Link](/two)\n\n</Item>";
    let third = "<Item name=\"Three\" />";
    let list = |items: [&str; 3]| {
        format!(
            "Before.\n\n<List>\n{}\n</List>\n\nAfter.\n",
            items.join("\n\n")
        )
    };
    let mut editor = Editor::open(&list([first, second, third]), &BodySyntax::MDX);
    let doc = editor.state.doc.clone();
    let start = doc.content[0].node_size() + 2;
    let items = &doc.content[1].content[0].content;
    let source = start + items[0].node_size();
    let moved = body_node_move_transaction(&editor.state, source, start, true).unwrap();
    let before = editor.state.clone();
    editor.state = editor.state.apply(moved);
    assert_eq!(editor.save(), list([second, first, third]));
    editor.state = before;
    let end = source + items[1].node_size() + items[2].node_size();
    let moved = body_node_move_transaction(&editor.state, source, end, true).unwrap();
    editor.state = editor.state.apply(moved);
    assert_eq!(editor.save(), list([first, third, second]));
}

/// The same with everything in the container indented, whatever is between the
/// components in it.
#[test]
fn a_moved_component_keeps_its_indentation() {
    let first = "  <Item name=\"One\">\n    First,\n    on two lines.\n  </Item>";
    let second = "  <Item\n    name=\"Two\"\n  >\n    Second with a [link](/two)\n  </Item>";
    let third = "  <Item name=\"Three\">Third</Item>";
    for between in ["\n", "\n\n", "\n  \n"] {
        let list = |items: [&str; 3]| format!("<List>\n{}\n</List>\n", items.join(between));
        let editor = Editor::open(&list([first, second, third]), &BodySyntax::MDX);
        let start = 2;
        let items = editor.state.doc.content[0].content[0].content.clone();
        let size = |index: usize| items[index].node_size();
        let last = start + size(0) + size(1);
        let moves = [
            (last, start, [third, first, second]),
            (start, last + size(2), [second, third, first]),
            (start + size(0), start, [second, first, third]),
        ];
        for (source, target, expected) in moves {
            let mut editor = Editor::open(&list([first, second, third]), &BodySyntax::MDX);
            let moved = body_node_move_transaction(&editor.state, source, target, true);
            editor.state = editor.state.apply(moved.unwrap());
            assert_eq!(editor.save(), list(expected), "between {between:?}");
        }
    }
}

/// An edit in one component leaves the source of the others alone, wherever
/// they're moved to after it.
#[test]
fn an_edit_and_a_move_leave_other_components_alone() {
    let item = |n: usize| {
        format!("  <Item\n    name=\"n{n}\"\n    role=\"r\"\n  >\n    Text {n}.\n\n    ```python\n    if a:\n        b\n    ```\n  </Item>")
    };
    // A tab anywhere made this looser once.
    for other in [
        "",
        "\n\n  <Code>\n    ```js\n    \tif (a) b();\n    ```\n  </Code>",
    ] {
        let source = format!(
            "<List>\n{}\n\n{}\n\n{}{other}\n</List>\n",
            item(1),
            item(2),
            item(3)
        );
        let mut editor = Editor::open(&source, &BodySyntax::MDX);
        editor.replace("Text 1", "Edited 1");
        editor.save();
        let items = editor.state.doc.content[0].content[0].content.clone();
        let second = 2 + items[0].node_size();
        let moved = body_node_move_transaction(&editor.state, second, 2, true).unwrap();
        editor.state = editor.state.apply(moved);
        let saved = editor.save();
        assert!(
            saved.starts_with(&format!("<List>\n{}\n", item(2))),
            "{saved}"
        );
        assert!(saved.contains(&item(3)), "{saved}");
        assert!(
            saved.contains(other) && saved.contains("Edited 1."),
            "{saved}"
        );
    }
}

/// MDX can't read a closing tag right behind text when the opening one is on
/// a line of its own.
#[test]
fn a_closing_tag_stays_on_its_line() {
    let body = "<List>\n  Some text.\n  <Item />\n</List>\n";
    let mut editor = Editor::open(body, &BodySyntax::MDX);
    let slot = editor.state.doc.content[0].content[0].clone();
    let item = 2 + slot.content[0].node_size();
    let mut tr = editor.state.tr();
    tr.delete(item, item + slot.content[1].node_size()).unwrap();
    editor.state = editor.state.apply(tr);
    let saved = editor.save();
    assert!(
        saved.ends_with("\n</List>\n") && saved.contains("Some text."),
        "{saved}"
    );
}

#[test]
fn a_list_in_a_component_with_text_before_it_opens() {
    let body = "<Card>\nOne.\n\nTwo.\n\n- a\n- b\n</Card>\n";
    let mut editor = Editor::open(body, &BodySyntax::MDX);
    assert!(editor.body.loss().is_none());
    editor.replace("Two", "Three");
    assert_eq!(editor.save(), body.replace("Two", "Three"));
}

#[test]
fn undo_brings_back_an_import() {
    let body = "import A from './A.astro';\nimport B from './B.astro';\n\n<A />\n\n<B />\n";
    let mut editor = Editor::open(body, &BodySyntax::MDX);
    let before = editor.state.clone();
    let size = editor.state.doc.content[0].node_size();
    let mut tr = editor.state.tr();
    tr.delete(0, size).unwrap();
    editor.state = editor.state.apply(tr);
    assert!(!editor.save().contains("import A"));
    editor.state = before.clone();
    assert_eq!(editor.save(), body);
    // One that the text has itself by then isn't written twice.
    let mut tr = before.tr();
    tr.delete(0, size).unwrap();
    editor.state = before.apply(tr);
    editor.save();
    let own = "import A from './other.astro';\n\n<A />\n";
    assert_eq!(
        editor.body.imports.compose(own).matches("import A").count(),
        1
    );
}

/// Moved out of what holds it, a component still is as it was, only without
/// the indentation it had there.
#[test]
fn a_component_moved_out_keeps_its_source() {
    let tight = |n: usize| format!("<Item\n  name=\"n{n}\">Text {n}.</Item>");
    let open = |n: usize| format!("<Item\n  name=\"n{n}\"\n  role=\"r\"\n>\n  Text {n}.\n</Item>");
    for item in [&open as &dyn Fn(usize) -> String, &tight] {
        let list = |items: &[String]| format!("<List>\n{}\n</List>", items.join("\n\n"));
        let body = format!("{}\n", list(&[item(1), item(2), item(3)]));
        let open = || Editor::open(&body, &BodySyntax::MDX);
        let (editor, whole) = (open(), open().state.doc.content[0].node_size());
        let items = editor.state.doc.content[0].content[0].content.clone();
        let second = 2 + items[0].node_size();
        let third = second + items[1].node_size();
        let mut below = open();
        let moved = body_node_move_transaction(&below.state, third, whole, true).unwrap();
        below.state = below.state.apply(moved);
        let expected = format!("{}\n\n{}\n", list(&[item(1), item(2)]), item(3));
        assert_eq!(below.save(), expected);
        let mut above = open();
        let moved = body_node_move_transaction(&above.state, second, 0, true).unwrap();
        above.state = above.state.apply(moved);
        let expected = format!("{}\n\n{}\n", item(2), list(&[item(1), item(3)]));
        assert_eq!(above.save(), expected);
    }
}

/// Formatters leave lists alone that have a blank line somewhere, so one that's added
/// doesn't bring any.
#[test]
fn an_added_component_is_as_close_as_the_others() {
    let added = || {
        let doc = Editor::open("<New />\n", &BodySyntax::MDX)
            .state
            .doc
            .clone();
        let mut node = (*doc.content[0]).clone();
        node.attrs.insert("raw".into(), serde_json::Value::Null);
        Arc::new(node)
    };
    for (space, count) in [("\n", 2), ("\n  ", 2), ("\n\n", 2), ("\n  ", 1)] {
        let items: Vec<_> = (0..count).map(|n| format!("<Item n=\"{n}\" />")).collect();
        let list = |items: &[String]| {
            let start = if space.contains("  ") { space } else { "\n" };
            format!("<List>{start}{}\n</List>\n", items.join(space))
        };
        let body = list(&items);
        for at in 0..=count {
            for times in 1..=2 {
                let mut editor = Editor::open(&body, &BodySyntax::MDX);
                let mut place = 2;
                let kept = editor.state.doc.content[0].content[0].content.clone();
                place += kept[..at]
                    .iter()
                    .map(|node| node.node_size())
                    .sum::<usize>();
                for _ in 0..times {
                    let mut tr = editor.state.tr();
                    tr.replace_with(place, place, vec![added()]).unwrap();
                    editor.state = editor.state.apply(tr);
                }
                let mut expected = items.clone();
                expected.splice(at..at, vec!["<New />".to_string(); times]);
                assert_eq!(editor.save(), list(&expected));
            }
        }
    }
}

/// What's added is laid out like what it's among, and nothing else changes, whatever
/// holds it and whatever is below that.
#[test]
fn an_added_component_changes_only_its_own_line() {
    let columns = "<Grid>\n  <Column>\n    <Item n=\"a\" />\n  </Column>\n  <Column>\n    <Item n=\"b\" />\n    <Item n=\"c\" />\n  </Column>\n</Grid>\n";
    let slots = "<Two>\n  <Fragment slot=\"left\">\n    <Item n=\"a\" />\n  </Fragment>\n  <Fragment slot=\"right\">\n    <Item n=\"b\" />\n  </Fragment>\n</Two>\n";
    let below = "<List>\n  <Item n=\"a\" />\n</List>\n\n<Card title=\"b\">\nWords.\n</Card>\n";
    let text = "<List>\n  <Item n=\"a\" />\n\n  Text with <Badge n=\"b\" />\n\n  <Item n=\"c\" />\n</List>\n";
    let new = Editor::open("<New />\n", &BodySyntax::MDX)
        .state
        .doc
        .content[0]
        .clone();
    for body in [columns, slots, below, text] {
        let state = Editor::open(body, &BodySyntax::MDX).state;
        let mut places = Vec::new();
        state.doc.descendants(|node, at, _, _| {
            if node.attrs.get("name").and_then(|name| name.as_str()) == Some("Item") {
                places.push(at + node.node_size());
            }
            true
        });
        for (place, item) in places.into_iter().zip(["a", "b", "c"]) {
            let item = if body == text && item == "b" {
                "c"
            } else {
                item
            };
            let mut editor = Editor::open(body, &BodySyntax::MDX);
            let mut node = (*new).clone();
            node.attrs.insert("raw".into(), serde_json::Value::Null);
            let mut tr = editor.state.tr();
            tr.replace_with(place, place, vec![Arc::new(node)]).unwrap();
            editor.state = editor.state.apply(tr);
            let expected: String = (body.lines())
                .flat_map(|line| {
                    let indent = &line[..line.len() - line.trim_start().len()];
                    let is_it = line.contains(&format!("n=\"{item}\"")) && line.contains("<Item");
                    let added = is_it.then(|| format!("{indent}<New />\n"));
                    [Some(format!("{line}\n")), added]
                })
                .flatten()
                .collect();
            assert_eq!(editor.save(), expected);
        }
    }
}

/// Its tag is over several lines, of which the last is easily left.
#[test]
fn nothing_is_left_of_a_component_that_went() {
    let body = "<List>\n  <Card title=\"a\" />\n  <Card\n    title=\"b\"\n    wide\n  />\n  <Card slot=\"right\" title=\"c\" />\n</List>\n";
    for gone in ["a", "b", "c"] {
        let mut editor = Editor::open(body, &BodySyntax::MDX);
        let mut found = None;
        editor.state.doc.descendants(|node, at, _, _| {
            let raw = node.attrs.get("raw").and_then(|raw| raw.as_str());
            if raw.is_some_and(|raw| {
                raw.starts_with("<Card") && raw.contains(&format!("title=\"{gone}\""))
            }) {
                found = Some(at..at + node.node_size());
            }
            true
        });
        let mut tr = editor.state.tr();
        let place = found.unwrap();
        tr.delete(place.start, place.end).unwrap();
        editor.state = editor.state.apply(tr);
        let saved = editor.save();
        assert_eq!(saved.matches("<Card").count(), 2, "{saved}");
        assert!(saved.lines().all(|line| line.trim() != ">"), "{saved}");
    }
}

/// MDX takes a component right below a line of text for part of that.
#[test]
fn a_component_below_text_keeps_its_distance() {
    let body = "<List>\n<Card title=\"a\">Words</Card>\n<Item n=\"b\" />\n\nText with <Badge n=\"t\" />\n</List>\n";
    let mut editor = Editor::open(body, &BodySyntax::MDX);
    let slot = &editor.state.doc.content[0].content[0];
    let size: usize = slot.content.iter().map(|node| node.node_size()).sum();
    let moved = body_node_move_transaction(&editor.state, 2, 2 + size, true).unwrap();
    editor.state = editor.state.apply(moved);
    assert!(editor.save().contains("<Badge n=\"t\" />\n\n<Card"));
}

/// Editing text that shares a line with a tag is an edit like any other.
#[test]
fn text_beside_a_closing_tag_can_be_edited() {
    let body = "<List>\n  <Item\n    name=\"n1\"\n    role=\"r\"\n  >Text 1.</Item>\n\n  * a\n  * b\n</List>\n";
    let mut editor = Editor::open(body, &BodySyntax::MDX);
    editor.replace("Text 1", "New");
    assert_eq!(editor.save(), body.replace("Text 1", "New"));
}

#[test]
fn text_stays_off_the_line_of_an_opening_tag() {
    let body = "<List>\n<Item />\n<Item>\nOne.\n</Item>\n</List>\n";
    let mut editor = Editor::open(body, &BodySyntax::MDX);
    editor.replace("One", "New");
    editor.save();
    let mut tr = editor.state.tr();
    let size = editor.state.doc.content[0].content[0].content[0].node_size();
    tr.delete(2, 2 + size).unwrap();
    editor.state = editor.state.apply(tr);
    assert_eq!(editor.save(), "<List>\n<Item>\nNew.\n</Item>\n</List>\n");
}

#[test]
fn an_import_shown_as_code_isnt_one() {
    let body = "import B from './B.astro';\n\n<B />\n\n```js\nimport B from './B.astro';\n```\n";
    let mut editor = Editor::open(body, &BodySyntax::MDX);
    let before = editor.state.clone();
    let mut tr = before.tr();
    tr.delete(0, before.doc.content[0].node_size()).unwrap();
    editor.state = before.apply(tr);
    editor.save();
    editor.state = before;
    assert_eq!(editor.save(), body);
}

#[test]
fn definitions_stay_when_what_is_around_them_goes() {
    let markdown = "[a][r]\n> b\nlazy\n{% if a %}\nc\n{% endif %}\n[r]: /u 'v'";
    let mut editor = Editor::open(markdown, &BodySyntax::MARKDOWN);
    editor.set_blocks(|blocks| blocks.truncate(1));
    assert_eq!(editor.save(), "[a][r]\n\n[r]: /u 'v'");
}

/// Blocks that mean something else somewhere else are written anew there.
#[test]
fn blocks_that_need_their_place() {
    let markdown = "a\n\n    code\n\nb\n\n```\nopen";
    let mut editor = Editor::open(markdown, &BodySyntax::MARKDOWN);
    editor.set_blocks(|blocks| {
        let list = LoadedBody::load("- item", &BodySyntax::MARKDOWN).doc;
        blocks.insert(1, list.content[0].clone());
        blocks.push(blocks[0].clone());
    });
    assert_eq!(
        editor.save(),
        "a\n\n- item\n\n```\ncode\n```\n\nb\n\n```\nopen\n```\n\na"
    );
}

#[test]
fn line_endings() {
    let markdown = "* a\r\n* b\r\n\r\n{{< x\r\n  y >}}\r\n\r\nEDIT\r\nc\r\n";
    let mut editor = Editor::open(markdown, &BodySyntax::MARKDOWN);
    assert_eq!(editor.save(), markdown);
    assert_eq!(
        editor.replace("EDIT", "d").save(),
        markdown.replace("EDIT", "d")
    );
    editor.set_blocks(|blocks| blocks.insert(1, blocks[0].clone()));
    assert!(!editor.save().replace("\r\n", "").contains('\n'));
    // A file that has both keeps both.
    keeps_around("a\r\nb\n\nc\r\n\nEDIT\n");
}

#[test]
fn imports() {
    let markdown =
        "import A from \"./A.astro\"\n\nimport B from \"./B.astro\"\n\n\n<A />\n<B/>\n\nEDIT\n";
    let mut editor = Editor::open(markdown, &BodySyntax::MDX);
    assert_eq!(
        editor.replace("EDIT", "x").save(),
        markdown.replace("EDIT", "x")
    );
    editor.set_blocks(|blocks| drop(blocks.remove(1)));
    assert_eq!(editor.save(), "import A from \"./A.astro\"\n\n<A />\n\nx\n");
    let crlf =
        "import A from \"./A.astro\"\r\nimport B from \"./B.astro\"\r\n\r\n<A />\r\n\r\n<B />\r\n";
    let mut editor = Editor::open(crlf, &BodySyntax::MDX);
    assert_eq!(editor.save(), crlf);
    editor.set_blocks(|blocks| drop(blocks.remove(1)));
    assert_eq!(
        editor.save(),
        "import A from \"./A.astro\"\r\n\r\n<A />\r\n"
    );
}

#[test]
fn empty_bodies() {
    for markdown in ["", "\n", "\n\n", "<!-- a -->\n", "[a]: /b\n"] {
        let mut editor = Editor::open(markdown, &BodySyntax::MARKDOWN);
        assert_eq!(editor.save(), markdown);
    }
    let mut editor = Editor::open("", &BodySyntax::MARKDOWN);
    let mut tr = editor.state.tr();
    tr.insert_text("a", Some((1, 1))).unwrap();
    editor.state = editor.state.apply(tr);
    assert_eq!(editor.save(), "a");
}

#[test]
fn what_cannot_be_written_anew() {
    let loss = |markdown, syntax| LoadedBody::load(markdown, syntax).loss();
    // Less-than signs start a tag in MDX, so Posto escapes them.
    let markdown = "import A from \"./A.astro\"\n\n<A />\n\n* a\n* I <3 b\n";
    let found = loss(markdown, &BodySyntax::MDX).unwrap();
    assert_eq!((found.line, found.source.as_str()), (6, "* I <3 b"));
    // Editing around it keeps it all the same.
    let saved = Editor::open(markdown, &BodySyntax::MDX)
        .replace("a", "c")
        .save();
    assert_eq!(saved, markdown.replace("* a", "* c"));

    for markdown in [
        "* a\n\n* b\n+ c",
        "_a_ __b__ `` c `` &amp; \\& \\[d\\] **`e`** [f][g] <https://h.i>\n\n[g]: /j",
        "0. a\n1. b\n\nSetext\n===\n\n\tcode\n\n***",
        "| a |\n|-|\n\n<br>\n</div>\n\n<!-- c -->",
    ] {
        assert_eq!(loss(markdown, &BodySyntax::MARKDOWN), None, "{markdown}");
    }
}

const BLOCKS: &[&str] = &[
    "One *two* __three__ [four][r].",
    "a\\\nb  \nc &amp; \\[d\\]",
    "# Heading #",
    "Under\nlined\n---",
    "* a\n\n* b\n  + c",
    "- [ ] a\n- [x] b",
    "3) a\n4) b\n   ```\n   c\n   ```",
    "> a\nlazy\n>\n> * b",
    "    indented\n\n    code",
    "~~~~js x\n```\n~~~~",
    "```\nnot closed",
    "| a |\n|---|\n| b |",
    "<div>\n*a*\n</div>",
    "</section>",
    "<!-- a -->",
    "***",
    "![a](<b c.png>)",
    "{{< a_b\n  c=\"*d*\" >}}",
    "{% if a %}\ntext {{ b_c }}\n{% endif %}",
    "[r]: /u 'v'",
    "[t]: {{ a }}/b 'c'\n[r]: /c",
    "[x y]: <z>\n[r]: /again",
    "&nbsp;",
    "Text[^1].\n\n[^1]: Note\n\n    more",
    "{{< note  `a` >}}\n* x\n\n* y\n{{</note>}}",
    "{{% note %}}z {{< figure >}}{{% /note %}}",
    "{{<figure src=\"a\"   n=1>}}",
    "{{< code >}}\n*d*\n\n{{< /code >}}",
];
const GAPS: &[&str] = &["\n", "\n\n", "\n\n\n", "\n \n\n\n", "\n\n\n\n\n\n"];

/// A Hugo site with some of the shortcodes above.
fn hugo() -> BodySyntax {
    let site = [
        ("note", Content::Markdown),
        ("figure", Content::None),
        ("code", Content::Verbatim),
    ];
    let site = site.map(|(name, content)| (name.to_string(), content));
    BodySyntax {
        templates: TemplateSyntax::HUGO,
        components: ComponentSyntax::Shortcodes(Arc::new(site.into_iter().collect())),
        unknown: None,
    }
}

/// Changes a block: leaves it out, moves or repeats it, puts a new one before
/// it, or types in it.
fn change(doc: &Arc<Node>, syntax: &BodySyntax, kind: u8, at: usize, to: usize) -> Arc<Node> {
    let mut blocks = doc.content.clone();
    if blocks.is_empty() {
        return doc.clone();
    }
    let (at, to) = (at % blocks.len(), to % blocks.len());
    match kind % 5 {
        0 => drop(blocks.remove(at)),
        1 => {
            let block = blocks.remove(at);
            blocks.insert(to.min(blocks.len()), block);
        }
        2 => blocks.insert(to, blocks[at].clone()),
        3 => {
            let new = BLOCKS[(at * 7 + to) % 9];
            let new = parse(new, syntax);
            blocks.splice(at..at, new.content.iter().cloned());
        }
        _ => {
            let mut from = 0;
            for block in &blocks[..at] {
                from += block.node_size();
            }
            let mut place = None;
            doc.nodes_between(from, from + blocks[at].node_size(), |node, at, _, _| {
                if node.is_text() && place.is_none() {
                    place = Some(at);
                }
                true
            });
            let Some(place) = place else {
                return doc.clone();
            };
            let config = EditorConfig {
                syntax: syntax.clone(),
                ..EditorConfig::default()
            };
            let state = EditorState::new(doc.clone(), config);
            let mut tr = state.tr();
            tr.insert_text("new", Some((place, place))).unwrap();
            return state.apply(tr).doc;
        }
    }
    let mut doc = Node::clone(doc);
    doc.content = blocks;
    Arc::new(doc)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1500, ..ProptestConfig::default() })]

    /// However the document changed, the file says what it does.
    #[test]
    fn saved_files_read_as_the_document(
        blocks in proptest::collection::vec((0..BLOCKS.len(), 0..GAPS.len()), 1..7),
        changes in proptest::collection::vec((any::<u8>(), 0usize..8, 0usize..8), 0..4),
        end in 0..GAPS.len(),
        shortcodes in any::<bool>(),
    ) {
        let syntax = &if shortcodes { hugo() } else { BodySyntax::MARKDOWN };
        // Only definitions are shown as text, as there's nothing else to show.
        prop_assume!(blocks.iter().any(|(block, _)| !BLOCKS[*block].contains("]: ")));
        let mut markdown = String::new();
        for (index, (block, gap)) in blocks.iter().enumerate() {
            if index > 0 {
                markdown.push_str(GAPS[*gap]);
            }
            markdown.push_str(BLOCKS[*block]);
        }
        markdown.push_str(GAPS[end]);
        let mut body = LoadedBody::load(&markdown, syntax);
        let mut doc = body.doc.clone();
        prop_assert_eq!(&body.compose(&doc), &markdown);

        for (kind, at, to) in changes {
            doc = change(&doc, syntax, kind, at, to);
        }
        let saved = body.compose(&doc);
        let style = body.original.style().clone();
        let anew = |doc: &Arc<Node>| {
            let doc = clear_component_raw(doc);
            let text = serialize_with(&doc, syntax, &style);
            // How many empty lines there are doesn't matter here, nor does the
            // space at the ends of texts.
            let lines = text.split('\n').map(|line| if line.trim().is_empty() { "" } else { line });
            let text = lines.collect::<Vec<_>>().join("\n");
            let parts = text.split("\n\n").map(|part| part.trim_matches('\n').trim_end());
            let shown = parts.filter(|part| !part.is_empty() && *part != "&nbsp;");
            shown.collect::<Vec<_>>().join("\n\n")
        };
        let expected = anew(&doc);
        let read = anew(&parse(&saved, syntax));
        // Text can lose the space at the start of its lines.
        let settled = |text: &str| anew(&parse(&anew(&parse(text, syntax)), syntax));
        let (read, expected) = (settled(&read), settled(&expected));
        prop_assert!(
            read == expected,
            "file:\n{markdown}\n\nsaved:\n{saved}\n\nreads:\n{read}\n\nexpected:\n{expected}"
        );
    }
}

/// Two lists of a kind right below each other are one, unless their markers
/// differ.
#[test]
fn lists_beside_each_other_stay_two() {
    let without = |markdown: &str, at: usize| {
        let mut editor = Editor::open(markdown, &BodySyntax::MARKDOWN);
        editor.set_blocks(|blocks| drop(blocks.remove(at)));
        let saved = editor.save();
        let kinds = |doc: &Node| {
            doc.content
                .iter()
                .map(|n| (n.kind, n.child_count()))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(&parse(&saved, &BodySyntax::MARKDOWN)),
            kinds(&editor.state.doc),
            "{saved}"
        );
        saved
    };
    assert_eq!(without("- a\n- b\n\ntext\n\n- c\n", 1), "- a\n- b\n\n* c\n");
    assert_eq!(without("* a\n\ntext\n\n*  c\n", 1), "* a\n\n-  c\n");
    assert_eq!(
        without("- a\n\ntext\n\n- b\n\n* c\n", 1),
        "- a\n\n+ b\n\n* c\n"
    );
    assert_eq!(
        without("1. a\n\ntext\n\n1. c\n2. d\n", 1),
        "1. a\n\n1) c\n2) d\n"
    );
    assert_eq!(without("- a\n\ntext\n\n1. c\n", 1), "- a\n\n1. c\n");
    // Inside of other blocks too.
    let list = parse("- a\n\ntext\n\n- b", &BodySyntax::MARKDOWN);
    let mut quote = Node::clone(&parse("> x", &BodySyntax::MARKDOWN).content[0]);
    quote.content = vec![list.content[0].clone(), list.content[2].clone()];
    let mut editor = Editor::open("x\n", &BodySyntax::MARKDOWN);
    editor.set_blocks(|blocks| *blocks = vec![Arc::new(quote.clone())]);
    assert_eq!(editor.save(), "> - a\n>\n> * b\n");

    // One of the empty paragraphs between them is left, and it's written as
    // blank lines.
    let markdown = "- a\n\n&nbsp;\n\n&nbsp;\n\n- b\n";
    assert_eq!(without(markdown, 1), "- a\n\n\n\n* b\n");
}

/// The definition is one for the whole document, so it doesn't go with the
/// quote that it's in.
#[test]
fn definitions_inside_other_blocks_stay() {
    let markdown = "[a][r]\n\n> quote\n>\n> [r]: /u 'v'\n\nend\n";
    let mut editor = Editor::open(markdown, &BodySyntax::MARKDOWN);
    editor.set_blocks(|blocks| drop(blocks.remove(1)));
    assert_eq!(editor.save(), "[a][r]\n\nend\n\n[r]: /u 'v'\n");
    // Unless nothing uses it any more.
    let mut editor = Editor::open(markdown, &BodySyntax::MARKDOWN);
    editor.set_blocks(|blocks| drop(blocks.drain(..2)));
    assert_eq!(editor.save(), "end\n");
}
