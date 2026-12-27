//! Input rules against TipTap. Replays the typing in
//! `tests/golden/editor-input-rules.json` (recorded by
//! `scripts/golden/richtext-editor.test.ts`) up to each case's first step
//! that is not typing or selecting, so the rules are checked on their own
//! without the commands and keymap the full replay in `golden_editor.rs`
//! needs. The rest are unit tests for the engine's edges.

use posto_richtext::input_rules::{self, run_group, RuleGroup};
use posto_richtext::markdown::BodySyntax;
use posto_richtext::model::{node_from_json, Node};
use posto_richtext::state::{EditorConfig, EditorState, Selection};
use serde_json::{json, Value};
use std::sync::Arc;

fn syntax(mdx: bool) -> BodySyntax {
    if mdx {
        BodySyntax::MDX
    } else {
        BodySyntax::MARKDOWN
    }
}

fn doc(value: Value) -> Arc<Node> {
    node_from_json(&value).expect("valid document")
}

fn state_at(doc: Arc<Node>, anchor: usize, head: usize, mdx: bool) -> EditorState {
    let config = EditorConfig {
        syntax: syntax(mdx),
        ..EditorConfig::default()
    };
    EditorState::with_selection(doc, Selection::text_unchecked(anchor, head), config)
}

/// Types `text` one code point at a time the way the golden harness does:
/// the input rules first, else a plain insert.
fn type_text(state: &mut EditorState, text: &str, time: &mut u64) {
    let mut first = true;
    for ch in text.chars() {
        if !first {
            *time += 10;
            state.clock = Some(*time);
        }
        first = false;
        let mut buf = [0u8; 4];
        let ch = ch.encode_utf8(&mut buf);
        let selection = state.selection;
        let (from, to) = (selection.from(), selection.to());
        if let Some(tr) = input_rules::handle_text_input(state, from, to, ch) {
            *state = state.apply(tr);
            continue;
        }
        let same_parent = selection.is_text()
            && match (state.doc.resolve(from), state.doc.resolve(to)) {
                (Ok(a), Ok(b)) => a.same_parent(&b),
                _ => false,
            };
        let mut tr = state.tr();
        if same_parent {
            tr.insert_text(ch, Some((from, to))).expect("insert text");
        } else {
            tr.insert_text(ch, None).expect("insert text");
            tr.scroll_into_view();
        }
        *state = state.apply(tr);
    }
}

fn selection_json(selection: &Selection) -> Value {
    json!({"type": "text", "anchor": selection.anchor, "head": selection.head})
}

/// Replays one case's leading typing steps; returns the first mismatch.
fn replay(case: &Value) -> Result<usize, String> {
    let mdx = case["mdx"].as_bool().unwrap_or(false);
    let start = doc(case["doc"].clone());
    let selection = &case["selection"];
    if selection["type"] != "text" {
        return Ok(0);
    }
    let anchor = selection["anchor"].as_u64().unwrap_or(0) as usize;
    let head = selection["head"].as_u64().unwrap_or(0) as usize;
    let mut state = state_at(start.clone(), anchor, head, mdx);
    let mut expected_doc = serde_json::to_value(&*start).unwrap_or(Value::Null);
    let mut replayed = 0;
    for (index, step) in case["steps"].as_array().into_iter().flatten().enumerate() {
        let mut time = step["time"].as_u64().unwrap_or(0);
        state.clock = Some(time);
        let action = &step["action"];
        if let Some(text) = action.get("type").and_then(Value::as_str) {
            type_text(&mut state, text, &mut time);
        } else if let Some(sel) = action.get("select").filter(|sel| sel["type"] == "text") {
            let mut tr = state.tr();
            let anchor = sel["anchor"].as_u64().unwrap_or(0) as usize;
            let head = sel["head"].as_u64().unwrap_or(0) as usize;
            tr.set_selection(Selection::text_unchecked(anchor, head));
            state = state.apply(tr);
        } else {
            break;
        }
        if let Some(doc) = step.get("doc") {
            expected_doc = doc.clone();
        }
        let got = serde_json::to_value(&*state.doc).unwrap_or(Value::Null);
        if got != expected_doc {
            return Err(format!(
                "step {index} {action}: doc\n  got  {got}\n  want {expected_doc}"
            ));
        }
        if step["selection"]["type"] == "text"
            && selection_json(&state.selection) != step["selection"]
        {
            return Err(format!(
                "step {index} {action}: selection {} want {}",
                selection_json(&state.selection),
                step["selection"]
            ));
        }
        let marks = state.stored_marks.as_ref().map_or(Value::Null, |marks| {
            serde_json::to_value(marks).unwrap_or(Value::Null)
        });
        if marks != step["storedMarks"] {
            return Err(format!(
                "step {index} {action}: storedMarks {marks} want {}",
                step["storedMarks"]
            ));
        }
        replayed += 1;
    }
    Ok(replayed)
}

#[test]
fn typing_matches_tiptap() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/editor-input-rules.json"
    );
    let fixture: Value =
        serde_json::from_str(&std::fs::read_to_string(path).expect("fixture")).expect("json");
    let mut failures = Vec::new();
    let mut steps = 0;
    for case in fixture["cases"].as_array().into_iter().flatten() {
        let name = case["name"].as_str().unwrap_or("");
        // Autolink is Link's appendTransaction, not an input rule; the full
        // golden replay covers it.
        if name.starts_with("autolink") {
            continue;
        }
        match replay(case) {
            Ok(count) => steps += count,
            Err(message) => failures.push(format!("{name}: {message}")),
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    assert!(steps >= 55, "only {steps} steps replayed");
}

fn paragraph(text: &str) -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": text}]}]})
}

#[test]
fn enter_runs_rules_with_a_newline() {
    // TipTap's plugins try their rules on Enter too: a code fence followed
    // by Enter becomes a code block.
    let state = state_at(doc(paragraph("```rust")), 8, 8, false);
    let tr = run_group(&state, RuleGroup::CodeBlock, 8, 8, "\n").expect("rule fires");
    let next = state.apply(tr);
    assert_eq!(
        serde_json::to_value(&*next.doc).unwrap_or(Value::Null)["content"][0],
        json!({"type": "codeBlock", "attrs": {"language": "rust"}})
    );
    assert!(run_group(&state, RuleGroup::Heading, 8, 8, "\n").is_none());
}

#[test]
fn records_what_backspace_undoes() {
    let state = state_at(doc(paragraph("#")), 2, 2, false);
    let tr = input_rules::handle_text_input(&state, 2, 2, " ").expect("heading rule");
    let undo = tr.meta.input_rule.clone().expect("undo record");
    assert_eq!((undo.from, undo.to, undo.text.as_str()), (2, 2, " "));
    assert_eq!(undo.steps.len(), tr.steps.len());
    assert_eq!(undo.docs.len(), undo.steps.len());
    assert_eq!(undo.docs[0], state.doc);
}

#[test]
fn nothing_fires_in_code() {
    let code_block = doc(
        json!({"type": "doc", "content": [{"type": "codeBlock", "content": [{"type": "text", "text": "#"}]}]}),
    );
    let state = state_at(code_block, 2, 2, false);
    assert!(input_rules::handle_text_input(&state, 2, 2, " ").is_none());
    let code_mark = doc(
        json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": "**a*", "marks": [{"type": "code"}]}
        ]}]}),
    );
    let state = state_at(code_mark, 5, 5, false);
    assert!(input_rules::handle_text_input(&state, 5, 5, "*").is_none());
}

#[test]
fn ordered_list_joins_only_when_it_continues_the_numbering() {
    let list = |start: u64| {
        doc(json!({"type": "doc", "content": [
            {"type": "orderedList", "attrs": {"start": start}, "content": [
                {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "a"}]}]}
            ]},
            {"type": "paragraph", "content": [{"type": "text", "text": "2."}]}
        ]}))
    };
    // The list takes 7 positions; the paragraph's text starts at 8.
    let joined = state_at(list(1), 10, 10, false);
    let next = joined.apply(input_rules::handle_text_input(&joined, 10, 10, " ").expect("rule"));
    assert_eq!(next.doc.content[0].child_count(), 2);

    let separate = state_at(list(5), 10, 10, false);
    let next =
        separate.apply(input_rules::handle_text_input(&separate, 10, 10, " ").expect("rule"));
    assert_eq!(next.doc.content[0].child_count(), 1);
    assert_eq!(next.doc.content[1].attrs["start"], json!(2));
}

#[test]
fn marks_respect_non_ascii_offsets() {
    let state = state_at(doc(paragraph("é _ü 中*")), 12, 12, false);
    // `_ü 中*` is not closed by `_`; italic needs `_…_`.
    assert!(input_rules::handle_text_input(&state, 12, 12, "*").is_none());
    let state = state_at(doc(paragraph("é _ü 中")), 11, 11, false);
    let next = state.apply(input_rules::handle_text_input(&state, 11, 11, "_").expect("italic"));
    assert_eq!(
        serde_json::to_value(&*next.doc).unwrap_or(Value::Null)["content"][0]["content"],
        json!([
            {"type": "text", "text": "é "},
            {"type": "text", "text": "ü 中", "marks": [{"type": "italic"}]}
        ])
    );
}
