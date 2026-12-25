//! Typing speed in a long document. Run in release to get meaningful
//! numbers: `cargo test --release -p posto-richtext --test performance -- --nocapture`.
//! The release build must stay well under a millisecond per keystroke.

use posto_richtext::document::LoadedBody;
use posto_richtext::input_rules;
use posto_richtext::markdown::{serialize, BodySyntax};
use posto_richtext::model::{node_from_json, Node};
use posto_richtext::state::{EditorConfig, EditorState, Selection};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Instant;

fn long_document(paragraphs: usize) -> Arc<Node> {
    let mut blocks: Vec<Value> = Vec::with_capacity(paragraphs);
    for index in 0..paragraphs {
        blocks.push(match index % 5 {
            0 => json!({"type": "heading", "attrs": {"level": 2}, "content": [{"type": "text", "text": format!("Section {index} — überschrift")}]}),
            1 => json!({"type": "paragraph", "content": [
                {"type": "text", "text": "Some text with "},
                {"type": "text", "marks": [{"type": "bold"}], "text": "bold words"},
                {"type": "text", "text": " and a "},
                {"type": "text", "marks": [{"type": "link", "attrs": {"href": "https://example.com"}}], "text": "link"},
                {"type": "text", "text": " in the middle of a sentence that runs on for a while."}
            ]}),
            2 => json!({"type": "bulletList", "content": [
                {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "first item"}]}]},
                {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "second item 中文"}]}]}
            ]}),
            _ => json!({"type": "paragraph", "content": [{"type": "text", "text": format!("Paragraph {index}: lorem ipsum dolor sit amet, consectetur adipiscing elit 👍🏽.")}]}),
        });
    }
    node_from_json(&json!({"type": "doc", "content": blocks})).expect("valid document")
}

/// Types `text` at the caret the way the view does: input rules first,
/// then plain insertion. Returns the mean time per keystroke.
fn type_text(state: &mut EditorState, text: &str) -> f64 {
    let start = Instant::now();
    let mut count = 0;
    for ch in text.chars() {
        let mut buf = [0u8; 4];
        let ch = ch.encode_utf8(&mut buf);
        let (from, to) = (state.selection.from(), state.selection.to());
        let tr = match input_rules::handle_text_input(state, from, to, ch) {
            Some(tr) => tr,
            None => {
                let mut tr = state.tr();
                tr.insert_text(ch, Some((from, to))).expect("insert");
                tr
            }
        };
        *state = state.apply(tr);
        count += 1;
    }
    start.elapsed().as_secs_f64() * 1000.0 / count as f64
}

fn caret_in_middle(doc: &Arc<Node>) -> Selection {
    // The start of the text of the middle top-level block's first textblock.
    let mut pos = 0;
    for child in doc.content.iter().take(doc.child_count() / 2) {
        pos += child.node_size();
    }
    let resolved = doc.resolve(pos + 1).expect("position");
    Selection::near(&resolved, 1)
}

fn measure(syntax: &BodySyntax) -> f64 {
    let doc = long_document(5000);
    let selection = caret_in_middle(&doc);
    let mut state = EditorState::with_selection(
        doc,
        selection,
        EditorConfig {
            syntax: syntax.clone(),
            ..EditorConfig::default()
        },
    );
    state.clock = Some(1_000_000);
    // Warm up, then measure a sentence's worth of typing.
    type_text(&mut state, "warm up ");
    let per_key = type_text(
        &mut state,
        "The quick brown fox jumps over the lazy dog, twice. ",
    );
    assert!(posto_richtext::model::check(&state.doc).is_ok());
    per_key
}

#[test]
fn typing_in_a_5000_block_document() {
    let markdown = measure(&BodySyntax::MARKDOWN);
    let mdx = measure(&BodySyntax::MDX);
    eprintln!(
        "typing, 5,000 blocks: {markdown:.3} ms per key (Markdown), {mdx:.3} ms per key (MDX)"
    );
    if !cfg!(debug_assertions) {
        assert!(
            markdown < 1.0,
            "Markdown typing took {markdown:.3} ms per key"
        );
        assert!(mdx < 1.0, "MDX typing took {mdx:.3} ms per key");
    }
}

/// Every key also saves the body, and opening one checks what it can keep.
#[test]
fn saving_and_checking_a_5000_block_document() {
    let markdown = serialize(&long_document(5000), &BodySyntax::MARKDOWN);
    let time = |run: &mut dyn FnMut()| {
        let start = Instant::now();
        run();
        start.elapsed().as_secs_f64() * 1000.0
    };
    let mut loaded = None;
    let load = time(&mut || loaded = Some(LoadedBody::load(&markdown, &BodySyntax::MARKDOWN)));
    let mut loaded = loaded.expect("loaded");
    let check = time(&mut || assert_eq!(loaded.loss(), None));
    let selection = caret_in_middle(&loaded.doc);
    let doc = loaded.doc.clone();
    let mut state = EditorState::with_selection(doc, selection, EditorConfig::default());
    type_text(&mut state, "ab");
    loaded.compose(&state.doc);
    type_text(&mut state, "c");
    let save = time(&mut || assert_eq!(loaded.compose(&state.doc).len(), markdown.len() + 3));
    eprintln!("5,000 blocks: {load:.1} ms to load, {check:.1} ms to check, {save:.2} ms to save");
    if !cfg!(debug_assertions) {
        assert!(check < load, "checking took {check:.1} ms");
        assert!(save < 5.0, "saving took {save:.2} ms");
    }
}
