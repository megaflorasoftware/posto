//! Template tags in what's pasted, which become the nodes that loading them
//! from a file gives. TypeScript pastes them as text.

use crate::markdown::templates::{block_length, find_templates};
use crate::model::{Attrs, Mark, MarkKind, Node, NodeKind};
use posto_core::TemplateSyntax;
use serde_json::Value;
use std::sync::Arc;

pub(super) enum Part<'a> {
    Text(&'a str),
    /// A tag on lines of its own, with its content if that's kept as it is.
    Block(&'a str),
}

/// Plain text, by the lines that are a template and those that aren't.
pub(super) fn parts(text: &str, syntax: TemplateSyntax) -> Vec<Part<'_>> {
    let mut parts = Vec::new();
    let (mut start, mut at) = (0, 0);
    while at < text.len() {
        let line = text[at..].find('\n').map_or(text.len(), |end| at + end + 1);
        // One line is part of the text it's pasted into.
        let block = block_length(&text[at..], syntax)
            .map(|length| at + length)
            .filter(|end| text[at..*end].contains('\n'));
        let Some(end) = block else {
            at = line;
            continue;
        };
        if start < at {
            parts.push(Part::Text(text[start..at].trim_matches('\n')));
        }
        parts.push(Part::Block(&text[at..end]));
        at = text[end..]
            .find('\n')
            .map_or(text.len(), |rest| end + rest + 1);
        start = at;
    }
    match parts.is_empty() {
        true => parts.push(Part::Text(text)),
        false if start < text.len() => {
            parts.push(Part::Text(text[start..].trim_matches('\n')));
        }
        false => {}
    }
    parts
}

pub(super) fn raw_node(kind: NodeKind, source: &str, marks: Vec<Mark>) -> Node {
    let mut attrs = Attrs::new();
    attrs.insert("source".into(), Value::from(source));
    let mut node = Node::new(kind, attrs, Vec::new());
    node.marks = marks;
    node
}

/// `nodes` with a node for each template in their text.
pub(super) fn read(nodes: &[Arc<Node>], syntax: TemplateSyntax) -> Vec<Arc<Node>> {
    let is_plain = |node: &Arc<Node>| {
        node.is_text() && !node.marks.iter().any(|mark| mark.kind == MarkKind::Code)
    };
    let mut out = Vec::with_capacity(nodes.len());
    for run in nodes.chunk_by(|a, b| is_plain(a) && is_plain(b)) {
        if !is_plain(&run[0]) {
            out.extend(run.iter().map(|node| {
                if node.content.is_empty() || node.kind == NodeKind::CodeBlock {
                    return node.clone();
                }
                let mut inside = Node::clone(node);
                inside.content = read(&node.content, syntax);
                Arc::new(inside)
            }));
            continue;
        }
        let text: String = run.iter().map(|node| node.text_str()).collect();
        let found = find_templates(&text, syntax);
        let mut start = 0;
        for node in run {
            let end = start + node.text_str().len();
            let mut from = start;
            for template in found
                .iter()
                .filter(|range| range.end > start && range.start < end)
            {
                if from < template.start {
                    let before = &text[from..template.start];
                    out.push(Arc::new(Node::text(before, node.marks.clone())));
                }
                if template.start >= start {
                    let source = &text[template.clone()];
                    let node = raw_node(NodeKind::RawInline, source, node.marks.clone());
                    out.push(Arc::new(node));
                }
                from = template.end.min(end);
            }
            if from < end {
                let after = &text[from..end];
                out.push(Arc::new(Node::text(after, node.marks.clone())));
            }
            start = end;
        }
    }
    out
}
