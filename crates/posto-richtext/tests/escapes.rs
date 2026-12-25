//! Text full of characters Markdown has a use for reads back as it was, with
//! only the escapes it needs.

use posto_richtext::markdown::{parse, serialize, BodySyntax};
use posto_richtext::model::{node_from_json, Node};
use proptest::prelude::*;
use serde_json::{json, Value};
use std::sync::Arc;

const PIECES: &[&str] = &[
    "a", "b c", " ", " ", "*", "**", "_", "__", "~", "~~", "`", "``", "[", "]", "(", ")", "<", ">",
    "&", "&amp;", "&copy;", "\\", "!", "#", "# ", "- ", "+ ", "1. ", "> ", "=", "-", "|", ":", "$",
    "{", "}", "\"", "é", "—", "x", "[x] ", "^", "/", "\n",
];

fn text(pieces: &[usize]) -> String {
    let text: String = pieces.iter().map(|at| PIECES[at % PIECES.len()]).collect();
    // White space at the ends of lines isn't part of a paragraph, and four
    // spaces make code.
    let lines: Vec<&str> = text
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let text = lines.join("\n");
    text.split(' ')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn paragraph(runs: &[(u8, Vec<usize>)]) -> Option<Value> {
    let mut content: Vec<Value> = Vec::new();
    let mut last = None;
    for (index, (mark, pieces)) in runs.iter().enumerate() {
        let text = text(pieces).replace('\n', if index == 0 { "\n" } else { " " });
        // Formatting next to other formatting has ambiguities of its own.
        let mark = if index % 2 == 0 { 0 } else { mark % 4 };
        if text.is_empty() || (last.is_some() && (last == Some(0)) == (mark == 0)) {
            continue;
        }
        let marks = match mark {
            1 => json!([{"type": "bold"}]),
            2 => json!([{"type": "italic"}]),
            3 => json!([{"type": "link", "attrs": {"href": "/x"}}]),
            _ => json!([]),
        };
        let spaced = if content.is_empty() {
            text
        } else if mark == 0 {
            format!(" {text}")
        } else {
            text
        };
        let spaced = if mark == 0 && index + 1 < runs.len() {
            format!("{spaced} ")
        } else {
            spaced
        };
        content.push(json!({"type": "text", "text": spaced, "marks": marks}));
        last = Some(mark);
    }
    if let Some(end) = content.last_mut() {
        let text = end["text"].as_str().unwrap_or("").trim_end().to_string();
        if text.is_empty() {
            content.pop();
        } else {
            end["text"] = text.into();
        }
    }
    (!content.is_empty()).then(|| json!({"type": "paragraph", "content": content}))
}

fn check(block: Value, syntax: BodySyntax) -> Result<(), TestCaseError> {
    let doc: Arc<Node> = node_from_json(&json!({"type": "doc", "content": [block]})).unwrap();
    let markdown = serialize(&doc, syntax);
    // Posto takes these for lists, and other tools don't.
    let lettered = regex::Regex::new(r"(?m)^[a-zA-Z]+[.)]\s").unwrap();
    prop_assume!(!lettered.is_match(&markdown));
    // With formatting between them, these braces make a template.
    let template = regex::Regex::new(r"\{[{%#]").unwrap();
    prop_assume!(doc.content[0].content.len() == 1 || !template.is_match(&markdown));
    let read = parse(&markdown, syntax);
    let show = |doc: &Node| {
        let block = &doc.content[0];
        let runs = block.content.iter().map(|run| {
            let mark = run.marks.first().map(|mark| mark.kind);
            (mark, run.text.clone().unwrap_or_default())
        });
        format!("{:?} {:?}", block.kind, runs.collect::<Vec<_>>())
    };
    prop_assert!(
        read == doc,
        "{}\nwas {}\nreads {}",
        markdown,
        show(&doc),
        show(&read)
    );
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 3000, ..ProptestConfig::default() })]

    #[test]
    fn text_reads_back(pieces in proptest::collection::vec(0usize..100, 1..12)) {
        let text = text(&pieces);
        prop_assume!(!text.is_empty());
        check(json!({"type": "paragraph", "content": [{"type": "text", "text": text}]}), BodySyntax::MARKDOWN)?;
        let line = text.replace('\n', " ");
        check(json!({"type": "heading", "attrs": {"level": 2}, "content": [{"type": "text", "text": line}]}), BodySyntax::MARKDOWN)?;
    }

    #[test]
    fn formatted_text_reads_back(runs in proptest::collection::vec((any::<u8>(), proptest::collection::vec(0usize..100, 1..6)), 1..5)) {
        if let Some(block) = paragraph(&runs) {
            check(block, BodySyntax::MARKDOWN)?;
        }
    }
}
