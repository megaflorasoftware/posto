//! Task items while editing. TypeScript has no tasks, so no golden file does.

use posto_richtext::clipboard::{copy, paste, PasteInput};
use posto_richtext::commands::{keymap::handle_key, run, Command};
use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::{serialize, MarkdownOptions};
use posto_richtext::model::check;
use posto_richtext::state::{EditorConfig, EditorState, Selection};

/// Presses `key` where `|` is in `markdown`, and returns what that saves.
#[track_caller]
fn press(key: &str, markdown: &str) -> String {
    let options = MarkdownOptions::MARKDOWN;
    let doc = LoadedBody::load(markdown, options).doc;
    let mut caret = None;
    doc.nodes_between(0, doc.content_size(), |node, position, _, _| {
        if let Some(at) = node.text.as_deref().and_then(|text| text.find('|')) {
            caret = Some(position + at);
        }
        true
    });
    let caret = caret.expect("a caret");
    let state = EditorState::with_selection(
        doc,
        Selection::text_unchecked(caret, caret + 1),
        EditorConfig::default(),
    );
    let mut tr = state.tr();
    tr.delete(caret, caret + 1).unwrap();
    let state = state.apply(tr);
    let state = handle_key(&state, key).state;
    check(&state.doc).unwrap();
    serialize(&state.doc, options).trim_end().to_string()
}

#[test]
fn enter_adds_a_task_to_do() {
    assert_eq!(press("Enter", "- [x] one|two"), "- [x] one\n- [ ] two");
    assert_eq!(press("Enter", "- [ ] one|two"), "- [ ] one\n- [ ] two");
    assert_eq!(press("Enter", "- one|two"), "- one\n- two");
}

#[test]
fn enter_before_a_task_moves_it_down() {
    assert_eq!(press("Enter", "- [x] a\n- [x] |b"), "- [x] a\n- \n- [x] b");
}

#[test]
fn tasks_survive_nesting() {
    assert_eq!(press("Tab", "- [ ] a\n- [x] b|"), "- [ ] a\n  - [x] b");
    assert_eq!(
        press("Shift-Tab", "- [ ] a\n  - [x] b|"),
        "- [ ] a\n- [x] b"
    );
}

#[test]
fn leaving_a_nested_task_adds_one_to_the_list_around_it() {
    let options = MarkdownOptions::MARKDOWN;
    let doc = LoadedBody::load("- [x] a\n  - [ ] b", options).doc;
    // At the end of "b", then out of the item Enter made.
    let state = EditorState::with_selection(
        doc,
        Selection::text_unchecked(9, 9),
        EditorConfig::default(),
    );
    let state = handle_key(&handle_key(&state, "Enter").state, "Enter").state;
    check(&state.doc).unwrap();
    let list = &state.doc.content[0];
    assert_eq!(list.content.len(), 2);
    assert_eq!(list.content[1].attrs["checked"], false);
}

#[test]
fn tasks_survive_the_clipboard_and_changing_lists() {
    let options = MarkdownOptions::MARKDOWN;
    let markdown = "- [x] a\n- [ ] b";
    let doc = LoadedBody::load(markdown, options).doc;
    let end = doc.content_size();
    let state = EditorState::with_selection(
        doc,
        Selection::text_unchecked(3, end - 3),
        EditorConfig::default(),
    );

    let (_, tr) = run(&state, &Command::ToggleOrderedList);
    let numbered = state.apply(tr.unwrap());
    assert_eq!(
        serialize(&numbered.doc, options).trim_end(),
        "1. [x] a\n2. [ ] b"
    );

    let copied = copy(&state).unwrap();
    let empty = EditorState::with_selection(
        LoadedBody::load("", options).doc,
        Selection::text_unchecked(1, 1),
        EditorConfig::default(),
    );
    let input = PasteInput {
        html: Some(copied.html),
        text: Some(copied.text),
        ..PasteInput::default()
    };
    let (_, tr) = paste(&empty, &input);
    let pasted = empty.apply(tr.unwrap());
    assert_eq!(serialize(&pasted.doc, options).trim_end(), markdown);
}
