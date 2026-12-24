//! Text inside textblocks: iteration over textblocks, and caret movement by
//! grapheme and by word. Inline leaves (images, hard breaks, chips) count as
//! one unit each, so movement steps over them whole.

use super::{Node, ResolvedPos};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

/// Every textblock overlapping `from..to`, with its position (before the
/// node), in document order.
pub fn textblocks_between(doc: &Arc<Node>, from: usize, to: usize) -> Vec<(usize, Arc<Node>)> {
    let mut blocks = Vec::new();
    doc.nodes_between(from, to, |node, pos, _, _| {
        if node.is_textblock() {
            blocks.push((pos, node.clone()));
            false
        } else {
            true
        }
    });
    blocks
}

pub fn textblocks(doc: &Arc<Node>) -> Vec<(usize, Arc<Node>)> {
    textblocks_between(doc, 0, doc.content_size())
}

/// A textblock's content flattened for segmentation: text as is, each inline
/// leaf as U+FFFC, with a map back to document offsets.
struct Flat {
    text: String,
    /// `(string offset, content offset)` at the start of each child.
    starts: Vec<(usize, usize, bool)>,
}

const OBJECT: char = '\u{FFFC}';

impl Flat {
    fn new(block: &Node) -> Flat {
        let mut text = String::new();
        let mut starts = Vec::new();
        let mut offset = 0;
        for child in &block.content {
            starts.push((text.len(), offset, child.is_text()));
            if child.is_text() {
                text.push_str(child.text_str());
            } else {
                text.push(OBJECT);
            }
            offset += child.node_size();
        }
        starts.push((text.len(), offset, false));
        Flat { text, starts }
    }

    fn to_string_offset(&self, content_offset: usize) -> usize {
        for window in self.starts.windows(2) {
            let (string_start, start, is_text) = window[0];
            let (_, end, _) = window[1];
            if content_offset >= start && content_offset < end {
                return if is_text {
                    string_start + (content_offset - start)
                } else {
                    string_start
                };
            }
        }
        self.text.len()
    }

    fn to_content_offset(&self, string_offset: usize) -> usize {
        for window in self.starts.windows(2) {
            let (string_start, start, is_text) = window[0];
            let (string_end, _, _) = window[1];
            if string_offset >= string_start && string_offset < string_end {
                return if is_text {
                    start + (string_offset - string_start)
                } else {
                    start
                };
            }
        }
        self.starts.last().map_or(0, |last| last.1)
    }
}

fn textblock_at(pos: &ResolvedPos) -> Option<(usize, Flat)> {
    let parent = pos.parent();
    parent
        .is_textblock()
        .then(|| (pos.start(pos.depth()), Flat::new(parent)))
}

/// The position one grapheme cluster after `pos` in its textblock, or
/// `None` at the end of the block.
pub fn next_grapheme(doc: &Arc<Node>, pos: usize) -> Option<usize> {
    let resolved = doc.resolve(pos).ok()?;
    let (start, flat) = textblock_at(&resolved)?;
    let offset = flat.to_string_offset(resolved.parent_offset);
    let (index, grapheme) = flat.text[offset..].grapheme_indices(true).next()?;
    Some(
        start
            + flat
                .to_content_offset(offset + index + grapheme.len())
                .max(resolved.parent_offset + 1),
    )
}

/// The position one grapheme cluster before `pos`, or `None` at the start.
pub fn prev_grapheme(doc: &Arc<Node>, pos: usize) -> Option<usize> {
    let resolved = doc.resolve(pos).ok()?;
    let (start, flat) = textblock_at(&resolved)?;
    let offset = flat.to_string_offset(resolved.parent_offset);
    let (index, _) = flat.text[..offset].grapheme_indices(true).next_back()?;
    Some(start + flat.to_content_offset(index))
}

fn is_word(segment: &str) -> bool {
    segment.chars().any(|c| c.is_alphanumeric() || c == '_')
}

/// The end of the next word after `pos` (skipping spaces and punctuation
/// first), like Option-Right on a Mac. `None` at the end of the block.
pub fn next_word_end(doc: &Arc<Node>, pos: usize) -> Option<usize> {
    let resolved = doc.resolve(pos).ok()?;
    let (start, flat) = textblock_at(&resolved)?;
    let offset = flat.to_string_offset(resolved.parent_offset);
    if offset >= flat.text.len() {
        return None;
    }
    let mut end = flat.text.len();
    for (index, segment) in flat.text[offset..].split_word_bound_indices() {
        if is_word(segment) || segment.starts_with(OBJECT) {
            end = offset + index + segment.len();
            break;
        }
    }
    Some(start + flat.to_content_offset(end))
}

/// The start of the word before `pos`, like Option-Left on a Mac.
pub fn prev_word_start(doc: &Arc<Node>, pos: usize) -> Option<usize> {
    let resolved = doc.resolve(pos).ok()?;
    let (start, flat) = textblock_at(&resolved)?;
    let offset = flat.to_string_offset(resolved.parent_offset);
    if offset == 0 {
        return None;
    }
    let mut found = 0;
    for (index, segment) in flat.text[..offset].split_word_bound_indices().rev() {
        if is_word(segment) || segment.starts_with(OBJECT) {
            found = index;
            break;
        }
    }
    Some(start + flat.to_content_offset(found))
}

/// The word (or run of other characters) around `pos`, for double-click
/// selection. Returns `(from, to)`.
pub fn word_at(doc: &Arc<Node>, pos: usize) -> Option<(usize, usize)> {
    let resolved = doc.resolve(pos).ok()?;
    let (start, flat) = textblock_at(&resolved)?;
    let offset = flat.to_string_offset(resolved.parent_offset);
    let mut best: Option<(usize, usize)> = None;
    for (index, segment) in flat.text.split_word_bound_indices() {
        let end = index + segment.len();
        if offset >= index && offset < end {
            best = Some((index, end));
            break;
        }
        // At the end of a word, prefer the word to the space after it.
        if offset == end && is_word(segment) {
            best = Some((index, end));
        }
    }
    let (from, to) = best?;
    Some((
        start + flat.to_content_offset(from),
        start + flat.to_content_offset(to),
    ))
}

/// Clamps `pos` down to the nearest valid position (never inside a UTF-8
/// character), for positions that come from outside, like hit testing.
pub fn clamp_position(doc: &Arc<Node>, pos: usize) -> usize {
    let mut pos = pos.min(doc.content_size());
    while pos > 0 && doc.resolve(pos).is_err() {
        pos -= 1;
    }
    pos
}
