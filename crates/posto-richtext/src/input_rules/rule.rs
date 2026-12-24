//! An input rule and what its finder matched, TipTap's `InputRule` and
//! `ExtendedRegExpMatchArray`.

use crate::model::{Node, ResolvedPos};
use crate::state::{EditorState, Transaction};
use std::sync::Arc;

/// The span of the document a rule replaces. `from` is where the match
/// would start if the typed text were already in the document; `to` is the
/// end of the range the text is being typed over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub from: usize,
    pub to: usize,
}

/// A finder's result in the shape of JavaScript's match array: `groups[0]`
/// is the whole match, then each capture group (`None` when it did not
/// take part). Offsets into the strings are UTF-8 bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuleMatch {
    pub groups: Vec<Option<String>>,
    /// `match.data.source`, which the HTML rules hand to their node.
    pub data_source: Option<String>,
}

impl RuleMatch {
    pub fn groups(full: &str, captures: Vec<Option<String>>) -> RuleMatch {
        let mut groups = Vec::with_capacity(captures.len() + 1);
        groups.push(Some(full.to_string()));
        groups.extend(captures);
        RuleMatch {
            groups,
            data_source: None,
        }
    }

    /// `match[0]`.
    pub fn full(&self) -> &str {
        self.group(0).unwrap_or("")
    }

    /// `match[index]`, `None` when out of range or not captured.
    pub fn group(&self, index: usize) -> Option<&str> {
        self.groups.get(index).and_then(|group| group.as_deref())
    }

    /// `match[index]` when JavaScript would find it truthy: present and not
    /// empty.
    pub fn truthy(&self, index: usize) -> Option<&str> {
        self.group(index).filter(|group| !group.is_empty())
    }
}

pub type Finder = Box<dyn Fn(&str) -> Option<RuleMatch>>;

/// Builds the rule's change into `tr`. `None` is the handler returning
/// `null`: the rule declines and the next one is tried. A handler that adds
/// no steps declines too.
pub type Handler = Box<dyn Fn(&EditorState, &mut Transaction, Range, &RuleMatch) -> Option<()>>;

pub struct InputRule {
    pub find: Finder,
    pub handler: Handler,
    /// Whether Backspace right after can undo the rule.
    pub undoable: bool,
}

/// TipTap's limit on how far back `getTextContentFromNodes` looks, in
/// JavaScript string units (UTF-16).
const MAX_MATCH: usize = 500;

/// `getTextContentFromNodes`: the text of `pos`'s parent up to `pos`, with
/// hard breaks as newlines and other atoms as `%leaf%`. Like TipTap, it
/// starts with the first node that reaches into the last 500 units, whole,
/// and descends into every node it visits.
pub fn text_before(pos: &ResolvedPos) -> String {
    let parent = pos.parent();
    let slice_end = pos.parent_offset;
    let slice_end_utf16 = utf16_offset(&parent.content, slice_end);
    let start = byte_offset(&parent.content, slice_end_utf16.saturating_sub(MAX_MATCH));
    let mut text = String::new();
    parent.nodes_between(start, slice_end, |node, node_pos, _, _| {
        let chunk = chunk_text(node);
        if node.is_atom() && !node.is_text() {
            text.push_str(&chunk);
        } else {
            let end = floor_char_boundary(&chunk, slice_end.saturating_sub(node_pos));
            text.push_str(&chunk[..end]);
        }
        true
    });
    text
}

/// A node's `toText` (only hard breaks have one), else its text content,
/// else `%leaf%`.
fn chunk_text(node: &Arc<Node>) -> String {
    if node.kind == crate::model::NodeKind::HardBreak {
        return "\n".to_string();
    }
    let content = node.text_content();
    if content.is_empty() {
        "%leaf%".to_string()
    } else {
        content
    }
}

fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn utf16_size(node: &Node) -> usize {
    if node.is_text() {
        node.text_str().encode_utf16().count()
    } else if node.is_leaf() {
        1
    } else {
        node.content
            .iter()
            .map(|child| utf16_size(child))
            .sum::<usize>()
            + 2
    }
}

/// The UTF-16 offset of byte position `pos` within `content`.
fn utf16_offset(content: &[Arc<Node>], pos: usize) -> usize {
    let mut bytes = 0;
    let mut units = 0;
    for child in content {
        let size = child.node_size();
        if bytes + size <= pos {
            bytes += size;
            units += utf16_size(child);
            continue;
        }
        let inside = pos - bytes;
        if child.is_text() {
            let text = child.text_str();
            return units
                + text[..floor_char_boundary(text, inside)]
                    .encode_utf16()
                    .count();
        }
        if inside == 0 {
            return units;
        }
        return units + 1 + utf16_offset(&child.content, inside - 1);
    }
    units
}

/// The last byte position within `content` whose UTF-16 offset is at most
/// `target`. A node ends after that position exactly when its UTF-16 end is
/// after `target`, so `nodes_between` visits the same nodes TipTap does.
fn byte_offset(content: &[Arc<Node>], target: usize) -> usize {
    let mut bytes = 0;
    let mut units = 0;
    for child in content {
        let size16 = utf16_size(child);
        if units + size16 <= target {
            bytes += child.node_size();
            units += size16;
            continue;
        }
        let remaining = target - units;
        if child.is_text() {
            let mut offset = 0;
            let mut used = 0;
            for c in child.text_str().chars() {
                if used + c.len_utf16() > remaining {
                    break;
                }
                used += c.len_utf16();
                offset += c.len_utf8();
            }
            return bytes + offset;
        }
        if remaining == 0 {
            return bytes;
        }
        return bytes + 1 + byte_offset(&child.content, remaining - 1);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::node_from_json;
    use serde_json::json;

    fn doc(content: serde_json::Value) -> Arc<Node> {
        node_from_json(&json!({"type": "doc", "content": content})).expect("valid doc")
    }

    #[test]
    fn leaves_and_breaks() {
        let doc = doc(json!([{"type": "paragraph", "content": [
            {"type": "text", "text": "a"},
            {"type": "hardBreak"},
            {"type": "text", "text": "bé"},
            {"type": "image", "attrs": {"src": "x"}},
            {"type": "text", "text": "cd"}
        ]}]));
        let end = doc.resolve(1 + 1 + 1 + 3 + 1 + 1).expect("position");
        assert_eq!(text_before(&end), "a\nbé%leaf%c");
    }

    #[test]
    fn long_text_is_kept_whole() {
        let long = "é".repeat(600);
        let doc = doc(json!([{"type": "paragraph", "content": [
            {"type": "text", "text": "x", "marks": [{"type": "bold"}]},
            {"type": "text", "text": long}
        ]}]));
        let end = doc.resolve(1 + 1 + 1200).expect("position");
        // The first node ends 600 units before the caret, so TipTap skips
        // it; the second starts earlier than 500 back but is taken whole.
        assert_eq!(text_before(&end), long);
    }

    #[test]
    fn short_nodes_within_the_window_count() {
        let doc = doc(json!([{"type": "paragraph", "content": [
            {"type": "text", "text": "x", "marks": [{"type": "bold"}]},
            {"type": "text", "text": "é".repeat(499)}
        ]}]));
        let end = doc.resolve(1 + 1 + 998).expect("position");
        assert_eq!(text_before(&end), format!("x{}", "é".repeat(499)));
    }
}
