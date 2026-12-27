//! Replays the editor fixtures in `tests/golden/editor-*.json`, recorded from
//! the real TipTap editor by `scripts/golden/richtext-editor.test.ts`, and
//! compares every step: document, selection, stored marks, toolbar state,
//! command results and clipboard output.
//!
//! Filters: `GOLDEN_FILE` (substring of the fixture file name) and
//! `GOLDEN_CASE` (substring of the case name). `GOLDEN_VERBOSE=1` prints
//! every failure in full instead of the first few.

use posto_richtext::clipboard::{self, PasteInput};
use posto_richtext::commands::{self, active::active_state, Command};
use posto_richtext::history;
use posto_richtext::input_rules;
use posto_richtext::markdown::BodySyntax;
use posto_richtext::model::{node_from_json, Node};
use posto_richtext::state::{
    ComponentSchemas, ComponentSlots, EditorConfig, EditorState, Selection, Transaction,
};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;

const KNOWN_DIFFERENCES: &str = include_str!("golden/editor-known-differences.txt");

fn syntax(mdx: bool) -> BodySyntax {
    if mdx {
        BodySyntax::MDX
    } else {
        BodySyntax::MARKDOWN
    }
}

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn selection_from_json(doc: &Arc<Node>, value: &Value) -> Result<Selection, String> {
    let pos = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .ok_or_else(|| format!("selection without {key}: {value}"))
    };
    match value.get("type").and_then(Value::as_str) {
        Some("text") => Ok(Selection::text_unchecked(pos("anchor")?, pos("head")?)),
        Some("node") => {
            Selection::node(doc, pos("anchor")?).ok_or_else(|| format!("no node at {value}"))
        }
        Some("all") => Ok(Selection::all(doc)),
        Some("gap") => Ok(Selection::gap(pos("anchor")?)),
        _ => Err(format!("unknown selection {value}")),
    }
}

fn selection_to_json(selection: &Selection) -> Value {
    if selection.is_all() {
        json!({"type": "all"})
    } else if selection.is_node() {
        json!({"type": "node", "anchor": selection.anchor})
    } else if selection.is_gap() {
        json!({"type": "gap", "anchor": selection.head})
    } else {
        json!({"type": "text", "anchor": selection.anchor, "head": selection.head})
    }
}

fn schemas_from_json(value: &Value) -> ComponentSchemas {
    let mut schemas = ComponentSchemas::new();
    if let Some(map) = value.as_object() {
        for (name, schema) in map {
            let slots = schema
                .get("slots")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter_map(|s| s.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let has_default_slot = schema
                .get("hasDefaultSlot")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            schemas.insert(
                name.clone(),
                ComponentSlots {
                    slots,
                    has_default_slot,
                },
            );
        }
    }
    schemas
}

/// What one step produced, in the fixture's terms.
struct Outcome {
    result: Value,
    can: Option<Value>,
    extra: Option<Value>,
}

impl Outcome {
    fn plain(result: Value) -> Outcome {
        Outcome {
            result,
            can: None,
            extra: None,
        }
    }
}

fn pos_arg(value: &Value, key: &str) -> Result<usize, String> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| format!("missing {key} in {value}"))
}

fn apply(state: &mut EditorState, tr: Transaction) {
    *state = state.apply(tr);
}

fn run_action(state: &mut EditorState, action: &Value, time: &mut u64) -> Result<Outcome, String> {
    if let Some(name) = action.get("command").and_then(Value::as_str) {
        let args = action
            .get("args")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let command = Command::from_json(name, &args)?;
        let can = commands::can(state, &command);
        let (result, tr) = commands::run(state, &command);
        let tr = tr.ok_or("command failed")?;
        apply(state, tr);
        return Ok(Outcome {
            result: json!(result),
            can: Some(json!(can)),
            extra: None,
        });
    }
    if let Some(links) = action.get("chain").and_then(Value::as_array) {
        let mut chain = Vec::new();
        for link in links {
            let name = link
                .get(0)
                .and_then(Value::as_str)
                .ok_or("bad chain link")?;
            let args = link
                .get(1)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            chain.push(Command::from_json(name, &args)?);
        }
        let can = commands::can_chain(state, &chain);
        let (result, tr) = commands::run_chain(state, &chain);
        let tr = tr.ok_or("chain failed")?;
        apply(state, tr);
        return Ok(Outcome {
            result: json!(result),
            can: Some(json!(can)),
            extra: None,
        });
    }
    if let Some(key) = action.get("key").and_then(Value::as_str) {
        let result = commands::keymap::handle_key(state, key);
        *state = result.state;
        if result.failed {
            return Err("key handler failed".into());
        }
        return Ok(Outcome::plain(json!(result.handled)));
    }
    if let Some(text) = action.get("type").and_then(Value::as_str) {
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
                apply(state, tr);
                continue;
            }
            let in_text = selection.is_text() && {
                let a = state.doc.resolve(from).map_err(|e| format!("{e:?}"))?;
                let b = state.doc.resolve(to).map_err(|e| format!("{e:?}"))?;
                a.same_parent(&b)
            };
            let mut tr = state.tr();
            if in_text {
                tr.insert_text(ch, Some((from, to)))
                    .map_err(|e| format!("{e:?}"))?;
            } else {
                tr.insert_text(ch, None).map_err(|e| format!("{e:?}"))?;
                tr.scroll_into_view();
            }
            apply(state, tr);
        }
        return Ok(Outcome::plain(Value::Null));
    }
    if let Some(sel) = action.get("select") {
        let selection = selection_from_json(&state.doc, sel)?;
        let mut tr = state.tr();
        tr.set_selection(selection);
        apply(state, tr);
        return Ok(Outcome::plain(Value::Null));
    }
    if let Some(paste) = action.get("paste") {
        let input = PasteInput {
            text: paste
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_string),
            html: paste
                .get("html")
                .and_then(Value::as_str)
                .map(str::to_string),
            plain: paste.get("plain").and_then(Value::as_bool).unwrap_or(false),
        };
        let (handled, tr) = clipboard::paste(state, &input);
        if let Some(tr) = tr {
            apply(state, tr);
        }
        return Ok(Outcome::plain(json!(handled)));
    }
    if action.get("copy").is_some() || action.get("cut").is_some() {
        let data = if action.get("cut").is_some() {
            clipboard::cut(state).map(|(data, tr)| {
                apply(state, tr);
                data
            })
        } else {
            clipboard::copy(state)
        };
        let handled = data.is_some();
        let data = data.unwrap_or_default();
        return Ok(Outcome {
            result: json!(handled),
            can: None,
            extra: Some(json!({"text": data.text, "html": data.html})),
        });
    }
    if action.get("undo").is_some() || action.get("redo").is_some() {
        let command = if action.get("undo").is_some() {
            Command::Undo
        } else {
            Command::Redo
        };
        let (result, tr) = commands::run(state, &command);
        if let Some(tr) = tr {
            apply(state, tr);
        }
        let _ = history::can_undo;
        return Ok(Outcome::plain(json!(result)));
    }
    if action.get("wait").is_some() {
        return Ok(Outcome::plain(Value::Null));
    }
    if let Some(spec) = action.get("move") {
        let source = pos_arg(spec, "source")?;
        let pos = pos_arg(spec, "pos")?;
        let block_boundary = spec
            .get("blockBoundary")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tr = commands::media::body_node_move_transaction(state, source, pos, block_boundary);
        let made = tr.is_some();
        if let Some(tr) = tr {
            apply(state, tr);
        }
        return Ok(Outcome::plain(json!(made)));
    }
    if let Some(spec) = action.get("insertMedia") {
        let pos = pos_arg(spec, "pos")?;
        let block_boundary = spec
            .get("blockBoundary")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let media: commands::media::MediaPick =
            serde_json::from_value(spec.get("media").cloned().unwrap_or(Value::Null))
                .map_err(|e| e.to_string())?;
        let (next_state, next) =
            commands::media::insert_media_at_location(state, &media, pos, block_boundary);
        *state = next_state;
        return Ok(Outcome {
            result: Value::Null,
            can: None,
            extra: Some(json!({"next": next})),
        });
    }
    if let Some(spec) = action.get("setSchemas") {
        let mut tr = state.tr();
        tr.meta.mdx_schemas = Some(Arc::new(schemas_from_json(spec)));
        apply(state, tr);
        return Ok(Outcome::plain(Value::Null));
    }
    if let Some(spec) = action.get("updateAttributes") {
        let pos = pos_arg(spec, "pos")?;
        let node = state.doc.node_at(pos).cloned().ok_or("no node")?;
        let mut attrs = node.attrs.clone();
        if let Some(map) = spec.get("attrs").and_then(Value::as_object) {
            for (key, value) in map {
                attrs.insert(key.clone(), value.clone());
            }
        }
        let mut tr = state.tr();
        tr.set_node_markup(pos, None, &attrs, None)
            .map_err(|e| format!("{e:?}"))?;
        apply(state, tr);
        return Ok(Outcome::plain(Value::Null));
    }
    if let Some(spec) = action.get("deleteNode") {
        let pos = pos_arg(spec, "pos")?;
        let node = state.doc.node_at(pos).cloned().ok_or("no node")?;
        let mut tr = state.tr();
        tr.delete(pos, pos + node.node_size())
            .map_err(|e| format!("{e:?}"))?;
        apply(state, tr);
        return Ok(Outcome::plain(Value::Null));
    }
    if action.get("emptyTransaction").is_some() {
        let tr = state.tr();
        apply(state, tr);
        return Ok(Outcome::plain(Value::Null));
    }
    Err(format!("unknown action {action}"))
}

fn doc_json(doc: &Node) -> Value {
    serde_json::to_value(doc).unwrap_or(Value::Null)
}

/// Runs one case; returns the first mismatch.
fn run_case(case: &Value) -> Result<(), String> {
    let mdx = case.get("mdx").and_then(Value::as_bool).unwrap_or(false);
    let doc =
        node_from_json(case.get("doc").ok_or("case without doc")?).map_err(|e| e.to_string())?;
    let selection =
        selection_from_json(&doc, case.get("selection").ok_or("case without selection")?)?;
    let config = EditorConfig {
        syntax: syntax(mdx),
        ..EditorConfig::default()
    };
    let mut state = EditorState::with_selection(doc.clone(), selection, config);
    let mut expected_doc = doc_json(&doc);
    let steps = case
        .get("steps")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (index, step) in steps.iter().enumerate() {
        let mut time = step.get("time").and_then(Value::as_u64).unwrap_or(0);
        state.clock = Some(time);
        let action = step.get("action").cloned().unwrap_or(Value::Null);
        let label = format!("step {index} {action}");
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut state = state.clone();
            let outcome = run_action(&mut state, &action, &mut time);
            (state, outcome)
        }))
        .map_err(|panic| {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            format!("{label}: panicked: {message}")
        })?;
        let (next, outcome) = outcome;
        state = next;
        let has_error = step.get("error").is_some();
        match outcome {
            Err(error) if !has_error => return Err(format!("{label}: error {error}")),
            Err(_) => {}
            Ok(outcome) => {
                if !has_error {
                    let want = step.get("result").cloned().unwrap_or(Value::Null);
                    if outcome.result != want {
                        return Err(format!("{label}: result {} want {want}", outcome.result));
                    }
                }
                if let (Some(want), Some(got)) = (step.get("can"), &outcome.can) {
                    if got != want {
                        return Err(format!("{label}: can {got} want {want}"));
                    }
                }
                if let (Some(want), Some(got)) = (step.get("extra"), &outcome.extra) {
                    if got != want {
                        return Err(format!("{label}: extra\n  got  {got}\n  want {want}"));
                    }
                }
            }
        }
        if let Some(doc) = step.get("doc") {
            expected_doc = doc.clone();
        }
        let got_doc = doc_json(&state.doc);
        if got_doc != expected_doc {
            return Err(format!(
                "{label}: doc\n  got  {got_doc}\n  want {expected_doc}"
            ));
        }
        if let Err(error) = posto_richtext::model::check(&state.doc) {
            return Err(format!("{label}: invalid doc {error}"));
        }
        let got = selection_to_json(&state.selection);
        let want = step.get("selection").cloned().unwrap_or(Value::Null);
        if got != want {
            return Err(format!("{label}: selection {got} want {want}"));
        }
        let got = match &state.stored_marks {
            Some(marks) => serde_json::to_value(marks).unwrap_or(Value::Null),
            None => Value::Null,
        };
        let want = step.get("storedMarks").cloned().unwrap_or(Value::Null);
        if got != want {
            return Err(format!("{label}: storedMarks {got} want {want}"));
        }
        let got = serde_json::to_value(active_state(&state)).unwrap_or(Value::Null);
        let want = step.get("active").cloned().unwrap_or(Value::Null);
        if got != want {
            return Err(format!("{label}: active\n  got  {got}\n  want {want}"));
        }
    }
    Ok(())
}

#[test]
fn editor_golden() {
    let file_filter = std::env::var("GOLDEN_FILE").unwrap_or_default();
    let case_filter = std::env::var("GOLDEN_CASE").unwrap_or_default();
    let verbose = std::env::var("GOLDEN_VERBOSE").is_ok();
    let known: Vec<&str> = KNOWN_DIFFERENCES
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let mut files: Vec<PathBuf> = std::fs::read_dir(golden_dir())
        .expect("golden dir")
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            name.starts_with("editor-") && name.ends_with(".json") && name != "editor-schema.json"
        })
        .collect();
    files.sort();
    let mut failures = Vec::new();
    let mut unexpected_passes = Vec::new();
    let mut total = 0;
    for path in files {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        if !name.contains(&file_filter) {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("fixture");
        let fixture: Value = serde_json::from_str(&text).expect("fixture json");
        let cases = fixture
            .get("cases")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut passed = 0;
        let mut count = 0;
        for case in &cases {
            let case_name = case.get("name").and_then(Value::as_str).unwrap_or("");
            if !case_name.contains(&case_filter) {
                continue;
            }
            count += 1;
            let id = format!("{name}: {case_name}");
            let is_known = known.contains(&id.as_str());
            match run_case(case) {
                Ok(()) => {
                    passed += 1;
                    if is_known {
                        unexpected_passes.push(id);
                    }
                }
                Err(error) if is_known => {
                    let _ = error;
                    passed += 1;
                }
                Err(error) => failures.push(format!("{id}\n  {error}")),
            }
        }
        total += count;
        eprintln!("{name}: {passed}/{count}");
    }
    let shown = if verbose {
        failures.len()
    } else {
        failures.len().min(15)
    };
    for failure in &failures[..shown] {
        eprintln!("FAIL {failure}");
    }
    for id in &unexpected_passes {
        eprintln!("PASSES BUT LISTED AS KNOWN: {id}");
    }
    eprintln!("{} of {total} cases failed", failures.len());
    assert!(
        failures.is_empty(),
        "{} golden cases failed",
        failures.len()
    );
}
