//! Find in the document: positions, case folding, marks, atoms and blocks.

use posto_richtext::model::{node_from_json, Node};
use posto_richtext::search::{find, SearchOptions};
use serde_json::{json, Value};
use std::sync::Arc;

fn doc(content: Value) -> Arc<Node> {
    node_from_json(&json!({ "type": "doc", "content": content })).expect("valid doc")
}

fn paragraph(content: Value) -> Value {
    json!({ "type": "paragraph", "content": content })
}

fn text(value: &str) -> Value {
    json!({ "type": "text", "text": value })
}

fn insensitive() -> SearchOptions {
    SearchOptions::default()
}

/// The matched text, read back from the document.
fn matched(doc: &Arc<Node>, query: &str, options: SearchOptions) -> Vec<String> {
    find(doc, query, options)
        .into_iter()
        .map(|(from, to)| doc.text_between(from, to, None, Some("\u{FFFC}")))
        .collect()
}

#[test]
fn finds_every_match_case_insensitively() {
    let d = doc(json!([paragraph(json!([text("Hello hello HELLO")]))]));
    assert_eq!(
        find(&d, "hello", insensitive()),
        vec![(1, 6), (7, 12), (13, 18)]
    );
    let sensitive = SearchOptions {
        case_sensitive: true,
    };
    assert_eq!(find(&d, "hello", sensitive), vec![(7, 12)]);
}

#[test]
fn matches_do_not_overlap() {
    let d = doc(json!([paragraph(json!([text("aaaa")]))]));
    assert_eq!(find(&d, "aa", insensitive()), vec![(1, 3), (3, 5)]);
}

#[test]
fn crosses_mark_boundaries_within_a_block() {
    let d = doc(json!([paragraph(json!([
        text("bo"),
        { "type": "text", "text": "ld", "marks": [{ "type": "bold" }] },
        text(" end")
    ]))]));
    assert_eq!(find(&d, "bold", insensitive()), vec![(1, 5)]);
}

#[test]
fn never_crosses_blocks() {
    let d = doc(json!([
        paragraph(json!([text("ab")])),
        paragraph(json!([text("cd")]))
    ]));
    assert!(find(&d, "bc", insensitive()).is_empty());
    assert_eq!(find(&d, "cd", insensitive()), vec![(5, 7)]);
}

#[test]
fn inline_atoms_are_never_matched() {
    let d = doc(json!([paragraph(json!([
        text("a"),
        { "type": "hardBreak" },
        text("b a b")
    ]))]));
    assert!(find(&d, "ab", insensitive()).is_empty());
    assert!(find(&d, "a\u{FFFC}b", insensitive()).is_empty());
    assert_eq!(find(&d, "b", insensitive()), vec![(3, 4), (7, 8)]);
}

#[test]
fn positions_are_bytes_and_never_split_characters() {
    let d = doc(json!([paragraph(json!([text("中文 é 👍 é")]))]));
    assert_eq!(matched(&d, "é", insensitive()), vec!["é", "é"]);
    let found = find(&d, "文", insensitive());
    assert_eq!(found, vec![(4, 7)]);
    assert_eq!(matched(&d, "👍", insensitive()), vec!["👍"]);
}

#[test]
fn folding_that_changes_length_maps_back_exactly() {
    // The Kelvin sign (3 bytes) lowercases to an ASCII k; "İ" (2 bytes)
    // lowercases to "i" plus a combining dot (3 bytes).
    let d = doc(json!([paragraph(json!([text("\u{212A}ilo İstanbul")]))]));
    let found = find(&d, "kilo", insensitive());
    assert_eq!(found, vec![(1, 7)]);
    assert_eq!(matched(&d, "kilo", insensitive()), vec!["\u{212A}ilo"]);
    assert_eq!(
        matched(&d, "i\u{307}stanbul", insensitive()),
        vec!["İstanbul"]
    );
    // A plain "i" is only part of what "İ" folds to, so it can't match it,
    // and "stanbul" alone still lands after the whole character.
    assert!(find(&d, "istanbul", insensitive()).is_empty());
    assert_eq!(find(&d, "stanbul", insensitive()), vec![(10, 17)]);
}

#[test]
fn greek_final_sigma_matches_sigma() {
    let d = doc(json!([paragraph(json!([text("ΟΔΥΣΣΕΥΣ")]))]));
    assert_eq!(matched(&d, "οδυσσευς", insensitive()), vec!["ΟΔΥΣΣΕΥΣ"]);
}

#[test]
fn empty_query_and_empty_blocks_find_nothing() {
    let d = doc(json!([{ "type": "paragraph" }, paragraph(json!([text("x")]))]));
    assert!(find(&d, "", insensitive()).is_empty());
    assert_eq!(find(&d, "x", insensitive()), vec![(3, 4)]);
}

#[test]
fn searches_code_blocks_and_nested_blocks() {
    let d = doc(json!([
        { "type": "codeBlock", "content": [text("let x = 1;")] },
        { "type": "blockquote", "content": [paragraph(json!([text("X marks")]))] }
    ]));
    assert_eq!(matched(&d, "x", insensitive()), vec!["x", "X"]);
}
