//! Find in the document body.
//!
//! Each textblock is searched on its own, as one string across its text
//! nodes whatever their marks, so a match never spans two blocks. Inline
//! leaves (images, hard breaks, inline HTML) stand in as U+FFFC, which no
//! match may include. Case-insensitive search lowercases both sides one
//! character at a time and maps matches back to the original characters,
//! so a match always starts and ends on character boundaries even when
//! lowercasing changes a character's length (`İ`, the Kelvin sign).

use crate::model::Node;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SearchOptions {
    pub case_sensitive: bool,
}

const LEAF: char = '\u{FFFC}';

/// Every match of `query`, as `(from, to)` document positions, in document
/// order and without overlaps.
pub fn find(doc: &Node, query: &str, options: SearchOptions) -> Vec<(usize, usize)> {
    let mut matches = Vec::new();
    if query.is_empty() || query.contains(LEAF) {
        return matches;
    }
    let needle = fold(query, options.case_sensitive).text;
    doc.descendants(|node, pos, _, _| {
        if node.is_textblock() {
            search_block(node, pos + 1, &needle, options, &mut matches);
            return false;
        }
        true
    });
    matches
}

/// A textblock's content as text, with each character's byte offset and
/// document position, plus one entry for the end.
fn block_text(block: &Node, content_start: usize) -> (String, Vec<(usize, usize)>) {
    let mut text = String::new();
    let mut starts = Vec::new();
    let mut pos = content_start;
    for child in &block.content {
        if child.is_text() {
            for (offset, c) in child.text_str().char_indices() {
                starts.push((text.len(), pos + offset));
                text.push(c);
            }
        } else {
            starts.push((text.len(), pos));
            text.push(LEAF);
        }
        pos += child.node_size();
    }
    starts.push((text.len(), pos));
    (text, starts)
}

/// Text after case folding, tied back to the characters it came from.
struct Folded {
    text: String,
    /// For every byte of `text`, the index of its source character.
    source: Vec<usize>,
    /// For every source character (and the end), where its folded form
    /// starts in `text`.
    starts: Vec<usize>,
}

fn fold(text: &str, case_sensitive: bool) -> Folded {
    let mut folded = Folded {
        text: String::with_capacity(text.len()),
        source: Vec::with_capacity(text.len()),
        starts: Vec::new(),
    };
    for (index, c) in text.chars().enumerate() {
        let before = folded.text.len();
        folded.starts.push(before);
        if case_sensitive {
            folded.text.push(c);
        } else {
            for lower in c.to_lowercase() {
                // Lowercasing keeps the final sigma apart from the
                // ordinary one; a search shouldn't.
                folded.text.push(if lower == 'ς' { 'σ' } else { lower });
            }
        }
        folded
            .source
            .extend(std::iter::repeat_n(index, folded.text.len() - before));
    }
    folded.starts.push(folded.text.len());
    folded
}

fn search_block(
    block: &Node,
    content_start: usize,
    needle: &str,
    options: SearchOptions,
    out: &mut Vec<(usize, usize)>,
) {
    let (text, starts) = block_text(block, content_start);
    if text.is_empty() || needle.is_empty() {
        return;
    }
    let hay = fold(&text, options.case_sensitive);
    let mut from = 0;
    while from < hay.text.len() {
        let Some(found) = hay.text[from..].find(needle) else {
            break;
        };
        let start = from + found;
        let end = start + needle.len();
        let first = hay.source[start];
        let last = hay.source[end - 1];
        // Only matches covering whole source characters count: part of a
        // character's lowercase expansion is not a match of it.
        let whole = hay.starts[first] == start && hay.starts[last + 1] == end;
        let has_leaf = (first..=last).any(|i| text[starts[i].0..].starts_with(LEAF));
        if whole && !has_leaf {
            out.push((starts[first].1, starts[last + 1].1));
            from = end;
        } else {
            from = start + hay.text[start..].chars().next().map_or(1, char::len_utf8);
        }
    }
}
