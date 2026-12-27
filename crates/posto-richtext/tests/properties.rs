//! Property tests: random edits on random documents must keep the document
//! schema-valid, every step must invert exactly, and mapping positions and
//! selections through a transaction must land on valid positions (never
//! inside a UTF-8 character).

use posto_richtext::commands::{self, keymap, Command, Content, InsertOptions};
use posto_richtext::input_rules;
use posto_richtext::markdown::BodySyntax;
use posto_richtext::model::{check, node_from_json, Attrs, Node};
use posto_richtext::state::{EditorConfig, EditorState, Selection, Transaction};
use proptest::prelude::*;
use serde_json::{json, Value};
use std::sync::Arc;

const WORDS: &[&str] = &["plain", "añadir", "👍🏽", "中文", "e\u{301}", "a b", "x"];

fn text_runs(seed: &[u8]) -> Vec<Value> {
    seed.iter()
        .enumerate()
        .map(|(index, byte)| {
            let text = format!(
                "{}{}",
                WORDS[*byte as usize % WORDS.len()],
                if index % 2 == 0 { " " } else { "" }
            );
            let marks: Vec<Value> = match byte % 5 {
                1 => vec![json!({"type": "bold"})],
                2 => vec![json!({"type": "italic"}), json!({"type": "strike"})],
                3 => vec![json!({"type": "link", "attrs": {"href": "/x"}})],
                4 => vec![json!({"type": "code"})],
                _ => vec![],
            };
            if marks.is_empty() {
                json!({"type": "text", "text": text})
            } else {
                json!({"type": "text", "text": text, "marks": marks})
            }
        })
        .collect()
}

fn paragraph(seed: &[u8]) -> Value {
    let mut content = text_runs(seed);
    if seed.first().is_some_and(|b| b % 7 == 0) {
        content.push(json!({"type": "hardBreak"}));
        content.push(json!({"type": "text", "text": "after"}));
    }
    if seed.first().is_some_and(|b| b % 11 == 0) {
        content.push(json!({"type": "image", "attrs": {"src": "/a.png"}}));
    }
    if content.is_empty() {
        json!({"type": "paragraph"})
    } else {
        json!({"type": "paragraph", "content": content})
    }
}

fn block(kind: u8, seed: &[u8]) -> Value {
    match kind % 8 {
        0 | 1 => paragraph(seed),
        2 => {
            json!({"type": "heading", "attrs": {"level": 1 + seed.len() % 6}, "content": text_runs(&seed[..seed.len().min(2)])})
        }
        3 => json!({"type": "bulletList", "content": [
            {"type": "listItem", "content": [paragraph(seed)]},
            {"type": "listItem", "content": [paragraph(&seed[..seed.len() / 2]), {"type": "orderedList", "content": [
                {"type": "listItem", "content": [paragraph(&[3, 4])]}
            ]}]}
        ]}),
        4 => json!({"type": "blockquote", "content": [paragraph(seed)]}),
        5 => {
            json!({"type": "codeBlock", "content": [{"type": "text", "text": "let x = 1;\nlet y = \"中\";"}]})
        }
        6 => json!({"type": "horizontalRule"}),
        _ => json!({"type": "blockImage", "attrs": {"src": "/b.png"}}),
    }
}

fn document(blocks: &[(u8, Vec<u8>)]) -> Arc<Node> {
    let content: Vec<Value> = blocks
        .iter()
        .map(|(kind, seed)| block(*kind, seed))
        .collect();
    node_from_json(&json!({"type": "doc", "content": content}))
        .expect("generated document is valid")
}

/// Every position `resolve` accepts.
fn valid_positions(doc: &Arc<Node>) -> Vec<usize> {
    (0..=doc.content_size())
        .filter(|pos| doc.resolve(*pos).is_ok())
        .collect()
}

fn selection_at(doc: &Arc<Node>, a: usize, b: usize, kind: u8) -> Selection {
    let positions = valid_positions(doc);
    let anchor = positions[a % positions.len()];
    let head = positions[b % positions.len()];
    let (Ok(anchor_pos), Ok(head_pos)) = (doc.resolve(anchor), doc.resolve(head)) else {
        unreachable!("positions come from resolve");
    };
    match kind % 6 {
        0 => Selection::near(&head_pos, 1),
        1 => Selection::all(doc),
        2 => Selection::node(doc, anchor).unwrap_or_else(|| Selection::near(&anchor_pos, -1)),
        _ => Selection::between(doc, &anchor_pos, &head_pos, None),
    }
}

fn command(op: u8, param: u8) -> Command {
    let level = 1 + param % 6;
    match op % 30 {
        0 => Command::ToggleBold,
        1 => Command::ToggleItalic,
        2 => Command::ToggleCode,
        3 => Command::SetLink {
            attrs: json!({"href": "https://example.com"})
                .as_object()
                .cloned()
                .unwrap_or_default(),
        },
        4 => Command::ToggleHeading { level },
        5 => Command::SetParagraph,
        6 => Command::ToggleBlockquote,
        7 => Command::ToggleBulletList,
        8 => Command::ToggleOrderedList,
        9 => Command::ToggleCodeBlock {
            attrs: Attrs::new(),
        },
        10 => Command::SinkListItem,
        11 => Command::LiftListItem,
        12 => Command::SplitBlock { keep_marks: true },
        13 => Command::SplitListItem {
            attrs: Attrs::new(),
        },
        14 => Command::JoinBackward,
        15 => Command::JoinForward,
        16 => Command::DeleteSelection,
        17 => Command::SetHorizontalRule,
        18 => Command::SetHardBreak,
        19 => Command::InsertContent {
            content: Content::Json(
                json!([{"type": "paragraph", "content": [{"type": "text", "text": "new 👍🏽"}]}, {"type": "horizontalRule"}]),
            ),
            options: InsertOptions::default(),
        },
        20 => Command::LiftEmptyBlock,
        21 => Command::CreateParagraphNear,
        22 => Command::ExitCode,
        23 => Command::UnsetAllMarks,
        24 => Command::ClearNodes,
        25 => Command::DeleteCurrentNode,
        26 => Command::SelectNodeBackward,
        27 => Command::UnsetLink,
        28 => Command::ToggleStrike,
        _ => Command::JoinUp,
    }
}

const KEYS: &[&str] = &[
    "Enter",
    "Backspace",
    "Delete",
    "Tab",
    "Shift-Tab",
    "ArrowRight",
    "ArrowLeft",
    "Mod-Enter",
    "Shift-Enter",
    "Mod-z",
    "Shift-Mod-z",
    "Mod-Backspace",
];
const TYPED: &[&str] = &[
    "# ", "- ", "1. ", "> ", "```", "**b**", "*i*", "`c`", "~~s~~", "---", "x", "中", "👍🏽", " ",
];

/// Checks one transaction against the state it was made from.
fn check_transaction(before: &EditorState, tr: &Transaction) -> Result<(), TestCaseError> {
    let doc = tr.doc().clone();
    prop_assert!(check(&doc).is_ok(), "invalid document: {:?}", check(&doc));
    for (index, step) in tr.steps.iter().enumerate() {
        let start = &tr.docs[index];
        let end = tr.docs.get(index + 1).unwrap_or(&doc);
        let applied = step.apply(start);
        prop_assert!(
            applied.as_ref().is_ok_and(|d| d == end),
            "step {index} does not replay"
        );
        let inverse = step.invert(start);
        prop_assert!(inverse.is_ok(), "step {index} does not invert");
        if let Ok(inverse) = inverse {
            let back = inverse.apply(end);
            prop_assert!(
                back.as_ref().is_ok_and(|d| d == start),
                "step {index} does not invert exactly"
            );
        }
    }
    let new_positions = valid_positions(&doc);
    for pos in valid_positions(&before.doc) {
        for assoc in [-1, 1] {
            let mapped = tr.mapping.map(pos, assoc);
            prop_assert!(
                new_positions.binary_search(&mapped).is_ok(),
                "{pos} mapped to invalid {mapped}"
            );
        }
    }
    let mapped = before.selection.map(&doc, &tr.mapping);
    prop_assert!(
        mapped.is_valid(&doc),
        "mapped selection {mapped:?} is invalid"
    );
    Ok(())
}

fn check_state(state: &EditorState) -> Result<(), TestCaseError> {
    prop_assert!(
        check(&state.doc).is_ok(),
        "invalid document: {:?}",
        check(&state.doc)
    );
    prop_assert!(
        state.selection.is_valid(&state.doc),
        "invalid selection {:?}",
        state.selection
    );
    Ok(())
}

fn blocks_strategy() -> impl Strategy<Value = Vec<(u8, Vec<u8>)>> {
    prop::collection::vec(
        (any::<u8>(), prop::collection::vec(any::<u8>(), 0..4)),
        1..6,
    )
}

fn ops_strategy() -> impl Strategy<Value = Vec<(u8, u8, u16, u16, u8)>> {
    prop::collection::vec(
        (
            any::<u8>(),
            any::<u8>(),
            any::<u16>(),
            any::<u16>(),
            any::<u8>(),
        ),
        1..10,
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    #[test]
    fn random_edits_stay_valid(blocks in blocks_strategy(), ops in ops_strategy(), mdx in any::<bool>()) {
        let doc = document(&blocks);
        let selection = Selection::at_start(&doc);
        let mut state = EditorState::with_selection(doc, selection, EditorConfig { syntax: if mdx { BodySyntax::MDX } else { BodySyntax::MARKDOWN }, ..EditorConfig::default() });
        state.clock = Some(1_000_000);
        for (kind, op, a, b, param) in ops {
            let selection = selection_at(&state.doc, a as usize, b as usize, param);
            let mut select = state.tr();
            select.set_selection(selection);
            state = state.apply(select);
            check_state(&state)?;
            state.clock = state.clock.map(|t| t + 700);
            match kind % 4 {
                0 | 1 => {
                    let command = command(op, param);
                    let (_, tr) = commands::run(&state, &command);
                    if let Some(tr) = tr {
                        check_transaction(&state, &tr)?;
                        state = state.apply(tr);
                    }
                }
                2 => {
                    let result = keymap::handle_key(&state, KEYS[op as usize % KEYS.len()]);
                    state = result.state;
                }
                _ => {
                    for ch in TYPED[op as usize % TYPED.len()].chars() {
                        let mut buf = [0u8; 4];
                        let text = ch.encode_utf8(&mut buf);
                        let (from, to) = (state.selection.from(), state.selection.to());
                        let tr = match input_rules::handle_text_input(&state, from, to, text) {
                            Some(tr) => tr,
                            None => {
                                let mut tr = state.tr();
                                if tr.insert_text(text, None).is_err() {
                                    continue;
                                }
                                tr
                            }
                        };
                        check_transaction(&state, &tr)?;
                        state = state.apply(tr);
                    }
                }
            }
            check_state(&state)?;
        }
    }

    #[test]
    fn undo_restores_the_document(blocks in blocks_strategy(), ops in ops_strategy()) {
        let doc = document(&blocks);
        let selection = Selection::at_start(&doc);
        let mut state = EditorState::with_selection(doc, selection, EditorConfig::default());
        state.clock = Some(1_000_000);
        // The first transaction appends the trailing paragraph; start after it.
        let first = state.tr();
        state = state.apply(first);
        let original = state.doc.clone();
        for (_, op, a, b, param) in ops {
            let selection = selection_at(&state.doc, a as usize, b as usize, param);
            let mut select = state.tr();
            select.set_selection(selection);
            state = state.apply(select);
            state.clock = state.clock.map(|t| t + 700);
            let (state_after, _) = commands::execute(&state, &command(op, param));
            state = state_after;
        }
        // TipTap's clearDocument rightly resets an emptied document whose
        // old selection covered everything; keep it out of this property.
        while let Some(mut tr) = posto_richtext::history::undo(&state) {
            tr.meta.prevent_clear_document = true;
            state = state.apply(tr);
        }
        prop_assert_eq!(&state.doc, &original);
    }
}

#[test]
fn positions_never_split_characters() {
    let doc = document(&[(0, vec![1, 2, 3, 4]), (2, vec![2, 3])]);
    for pos in valid_positions(&doc) {
        for step in [
            posto_richtext::model::text::next_grapheme(&doc, pos),
            posto_richtext::model::text::prev_grapheme(&doc, pos),
            posto_richtext::model::text::next_word_end(&doc, pos),
            posto_richtext::model::text::prev_word_start(&doc, pos),
        ]
        .into_iter()
        .flatten()
        {
            assert!(doc.resolve(step).is_ok(), "{pos} moved to invalid {step}");
        }
    }
    for pos in 0..=doc.content_size() {
        let clamped = posto_richtext::model::text::clamp_position(&doc, pos);
        assert!(doc.resolve(clamped).is_ok());
    }
}

#[test]
fn grapheme_movement_skips_whole_clusters() {
    let doc = node_from_json(&json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "a👍🏽e\u{301}b"}]}
    ]}))
    .expect("valid");
    let mut pos = 1;
    let mut stops = vec![pos];
    while let Some(next) = posto_richtext::model::text::next_grapheme(&doc, pos) {
        pos = next;
        stops.push(pos);
    }
    // "a" (1 byte), the thumbs-up with its skin tone (8 bytes), "é" as e +
    // combining accent (3 bytes), "b".
    assert_eq!(stops, vec![1, 2, 10, 13, 14]);
    let mut back = vec![pos];
    while let Some(previous) = posto_richtext::model::text::prev_grapheme(&doc, pos) {
        pos = previous;
        back.push(pos);
    }
    back.reverse();
    assert_eq!(back, stops);
}

#[test]
fn word_movement_matches_option_arrows() {
    let doc = node_from_json(&json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [{"type": "text", "text": "Añadir, the  word."}]}
    ]}))
    .expect("valid");
    let text = posto_richtext::model::text::next_word_end;
    // From the start: after "Añadir" (7 bytes), then after "the", then "word".
    assert_eq!(text(&doc, 1), Some(8));
    assert_eq!(text(&doc, 8), Some(13));
    assert_eq!(text(&doc, 13), Some(19));
    let back = posto_richtext::model::text::prev_word_start;
    assert_eq!(back(&doc, 19), Some(15));
    assert_eq!(back(&doc, 15), Some(10));
    assert_eq!(back(&doc, 10), Some(1));
    assert_eq!(posto_richtext::model::text::word_at(&doc, 4), Some((1, 8)));
}
